//! Fits an outline into a number of lines and tokens.
//!
//! Every file first gets its own line. Then all files are opened level by level, as long as
//! there is room, so that a large file costs its own details before it costs other files their
//! place. What does not fit is counted, never dropped silently.

use crate::output::{OutlineFile, OutlineSymbol};
use symcut_core::{FileOutline, Symbol};

/// A common estimate for source code and English.
const BYTES_PER_TOKEN: usize = 4;
/// Kept free for the closing line, or for the JSON around the files.
const RESERVED_BYTES: usize = 240;

/// The form in which the outline will be printed, which decides what a line costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Text,
    Json,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Space {
    pub(crate) lines: usize,
    pub(crate) tokens: usize,
    pub(crate) depth: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct Cost {
    lines: usize,
    bytes: usize,
}

impl Cost {
    fn add(&mut self, other: Self) {
        self.lines += other.lines;
        self.bytes += other.bytes;
    }
}

struct Room {
    lines: usize,
    bytes: usize,
}

impl Room {
    fn take(&mut self, cost: Cost) -> bool {
        let fits = cost.lines <= self.lines && cost.bytes <= self.bytes;
        if fits {
            self.lines -= cost.lines;
            self.bytes -= cost.bytes;
        }
        fits
    }
}

/// How much of a file is shown.
struct Plan {
    /// Levels that are shown in full.
    levels: usize,
    /// The number of top-level definitions shown when not even the first level fits.
    first: usize,
    costs: Vec<Cost>,
}

/// Returns the files that fit, and how many files and definitions were left out entirely.
pub(crate) fn fit(files: Vec<FileOutline>, space: Space, form: Form) -> (Vec<OutlineFile>, usize) {
    let bytes = space
        .tokens
        .saturating_mul(BYTES_PER_TOKEN)
        .saturating_sub(RESERVED_BYTES);
    let mut room = Room {
        lines: space.lines,
        bytes,
    };
    let mut omitted = 0;
    let mut planned: Vec<(FileOutline, Plan)> = Vec::new();
    for file in files {
        if room.take(header_cost(&file, form)) {
            let mut costs = Vec::new();
            measure(&file.outline.symbols, 0, form, &mut costs);
            costs.truncate(space.depth);
            planned.push((
                file,
                Plan {
                    levels: 0,
                    first: 0,
                    costs,
                },
            ));
        } else {
            omitted += 1;
        }
    }
    let deepest = planned
        .iter()
        .map(|(_, plan)| plan.costs.len())
        .max()
        .unwrap_or(0);
    for level in 0..deepest {
        for (_, plan) in planned.iter_mut().filter(|(_, plan)| plan.levels == level) {
            if plan.costs.get(level).is_some_and(|cost| room.take(*cost)) {
                plan.levels += 1;
            }
        }
    }
    for (file, plan) in planned.iter_mut().filter(|(_, plan)| plan.levels == 0) {
        let mut top = file.outline.symbols.iter().filter(|s| !s.detail);
        plan.first = top
            .by_ref()
            .take_while(|s| room.take(symbol_cost(s, 0, form)))
            .count();
    }
    let shown: Vec<OutlineFile> = planned
        .into_iter()
        .map(|(file, plan)| show(file, &plan))
        .collect();
    let cut: usize = shown.iter().map(|file| file.omitted).sum();
    (shown, omitted + cut)
}

fn show(file: FileOutline, plan: &Plan) -> OutlineFile {
    let top = file.outline.symbols.iter().filter(|s| !s.detail);
    let total = top.clone().count();
    let (count, levels) = if plan.levels == 0 {
        (plan.first, 1)
    } else {
        (total, plan.levels)
    };
    OutlineFile {
        path: file.path,
        language: file.language.name(),
        lines: file.outline.lines,
        partial: file.outline.partial,
        symbols: top.take(count).map(|s| open(s, levels)).collect(),
        omitted: total - count,
    }
}

/// Converts a symbol with `levels` levels, counting its own.
fn open(symbol: &Symbol, levels: usize) -> OutlineSymbol {
    let is_open = levels > 1 && !symbol.folded;
    let children = symbol
        .outlined()
        .filter(|_| is_open)
        .map(|child| open(child, levels - 1));
    OutlineSymbol {
        kind: symbol.kind.as_str(),
        name: symbol.name.clone(),
        signature: symbol.signature.clone(),
        start: symbol.span.start,
        end: symbol.span.end,
        children: children.collect(),
        folded: if is_open { 0 } else { nested(symbol) },
    }
}

/// All outlined definitions below a symbol.
fn nested(symbol: &Symbol) -> usize {
    symbol.outlined().map(|child| 1 + nested(child)).sum()
}

/// Adds the cost of each level to `costs`.
fn measure(symbols: &[Symbol], level: usize, form: Form, costs: &mut Vec<Cost>) {
    for symbol in symbols.iter().filter(|s| !s.detail) {
        if costs.len() <= level {
            costs.resize(level + 1, Cost::default());
        }
        if let Some(cost) = costs.get_mut(level) {
            cost.add(symbol_cost(symbol, level, form));
        }
        if !symbol.folded {
            measure(&symbol.children, level + 1, form, costs);
        }
    }
}

/// An upper bound: the longest line this file can start with.
fn header_cost(file: &FileOutline, form: Form) -> Cost {
    let labels = match form {
        Form::Text => " (12345 lines, typescript, partial parse, +12345)\n".len(),
        Form::Json => r#"{"path":"","language":"typescript","lines":12345,"partial":false,"symbols":[],"omitted":12345},"#.len(),
    };
    Cost {
        lines: 1,
        bytes: file.path.len() + labels,
    }
}

/// An upper bound: assumes that nested definitions are folded and counted.
fn symbol_cost(symbol: &Symbol, level: usize, form: Form) -> Cost {
    let bytes = match form {
        Form::Text => level + symbol.signature.len() + " 12345-12345  (+12345)\n".len(),
        Form::Json => {
            let row = serde_json::to_string(&open(symbol, 1)).map_or(0, |json| json.len());
            row + r#","children":[],"#.len()
        }
    };
    Cost { lines: 1, bytes }
}
