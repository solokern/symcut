//! Fits an outline into a number of lines and tokens.
//!
//! Every file first gets its own line. Then all files are opened level by level, as long as
//! there is room, so that a large file costs its own details before it costs other files their
//! place. Fields and other stored state come last: a method says more about a type than one of
//! its fields. What does not fit is counted, never dropped silently.

use crate::{
    output::{OutlineFile, OutlineSymbol},
    render,
};
use symcut_core::{FileOutline, Symbol};

/// A common estimate for source code and English.
const BYTES_PER_TOKEN: usize = 4;
/// Kept free for the closing lines, or for the JSON around the files. Enough for small numbers; what
/// is really needed is measured when everything is known.
const RESERVED_BYTES: usize = 280;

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

/// What fits, and how much was left out entirely.
#[derive(Debug, Default)]
pub(crate) struct Fitted {
    pub(crate) files: Vec<OutlineFile>,
    pub(crate) omitted_files: usize,
    /// Top-level definitions of the files that are shown.
    pub(crate) omitted_symbols: usize,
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
    fn new(space: Space, reserved: usize) -> Self {
        let bytes = space.tokens.saturating_mul(BYTES_PER_TOKEN);
        Self {
            lines: space.lines,
            bytes: bytes.saturating_sub(reserved.max(RESERVED_BYTES)),
        }
    }

    fn take(&mut self, cost: Cost) -> bool {
        let fits = cost.lines <= self.lines && cost.bytes <= self.bytes;
        if fits {
            self.lines -= cost.lines;
            self.bytes -= cost.bytes;
        }
        fits
    }
}

/// What the definitions on one level cost.
#[derive(Clone, Copy, Debug, Default)]
struct Level {
    code: Cost,
    /// Fields and other stored state.
    state: Cost,
}

/// How much of a file is shown.
#[derive(Default)]
struct Plan {
    /// Levels whose code is shown.
    levels: usize,
    /// Whether the stored state below the shown definitions is shown as well.
    state: bool,
    /// The number of top-level definitions shown when not even the first level fits.
    first: usize,
    costs: Vec<Level>,
}

impl Plan {
    /// The cost of the stored state directly below the definitions that are shown.
    fn state_cost(&self) -> Cost {
        let mut total = Cost::default();
        for level in self.costs.iter().take(self.levels + 1) {
            total.add(level.state);
        }
        total
    }
}

/// True when more files would only be counted, not shown: a file got no line any more, or the last
/// line is taken. Every file gets its line before any definition does, so the definitions in `files`
/// do not matter here.
pub(crate) fn is_full(files: &[FileOutline], space: Space, form: Form) -> bool {
    let mut room = Room::new(space, 0);
    let all_fit = files.iter().all(|file| room.take(header_cost(file, form)));
    !all_fit || room.lines == 0
}

/// `reserved` is the number of bytes that are printed besides the files.
pub(crate) fn fit(files: Vec<FileOutline>, space: Space, form: Form, reserved: usize) -> Fitted {
    let mut room = Room::new(space, reserved);
    let mut fitted = Fitted::default();
    let mut planned: Vec<(FileOutline, Plan)> = Vec::new();
    let mut files = files.into_iter();
    while let Some(file) = files.next() {
        if !room.take(header_cost(&file, form)) {
            // A later file with a shorter name might fit, but then nobody could tell which ones are
            // missing. What is shown is always the beginning.
            fitted.omitted_files = 1 + files.len();
            break;
        }
        let mut costs = Vec::new();
        measure(&file.outline.symbols, 0, form, &mut costs);
        costs.truncate(space.depth);
        let plan = Plan {
            costs,
            ..Plan::default()
        };
        planned.push((file, plan));
    }
    let deepest = planned.iter().map(|(_, plan)| plan.costs.len()).max();
    for level in 0..deepest.unwrap_or(0) {
        for (_, plan) in planned.iter_mut().filter(|(_, plan)| plan.levels == level) {
            let cost = plan.costs.get(level).map(|cost| cost.code);
            if cost.is_some_and(|cost| room.take(cost)) {
                plan.levels += 1;
            }
        }
    }
    for (file, plan) in &mut planned {
        if plan.levels > 0 {
            plan.state = room.take(plan.state_cost());
        } else {
            let mut top = file.outline.symbols.iter().filter(|s| !s.detail);
            plan.first = top
                .by_ref()
                .take_while(|s| room.take(symbol_cost(s, 0, form)))
                .count();
        }
    }
    let shown = planned.into_iter().map(|(file, plan)| show(file, &plan));
    fitted.files = shown.collect();
    fitted.omitted_symbols = fitted.files.iter().map(|file| file.omitted).sum();
    fitted
}

fn show(file: FileOutline, plan: &Plan) -> OutlineFile {
    let depth = plan.costs.len();
    let top = file.outline.symbols.iter().filter(|s| !s.detail);
    let total = top.clone().count();
    let (count, open) = if plan.levels == 0 {
        (plan.first, Open::default())
    } else {
        let state = plan.state.then_some(depth.saturating_sub(1));
        let open = Open {
            code: plan.levels - 1,
            state: state.unwrap_or(0),
        };
        (total, open)
    };
    OutlineFile {
        path: file.path,
        language: file.language.name(),
        lines: file.outline.lines,
        partial: file.outline.partial,
        symbols: top.take(count).map(|s| convert(s, open)).collect(),
        omitted: total - count,
    }
}

/// How many levels below a symbol are shown.
#[derive(Clone, Copy, Default)]
struct Open {
    code: usize,
    state: usize,
}

impl Open {
    fn shows(self, child: &Symbol) -> bool {
        if child.stored {
            self.state > 0
        } else {
            self.code > 0
        }
    }

    fn below(self) -> Self {
        Self {
            code: self.code.saturating_sub(1),
            state: self.state.saturating_sub(1),
        }
    }
}

fn convert(symbol: &Symbol, open: Open) -> OutlineSymbol {
    let (mut children, mut folded) = (Vec::new(), 0);
    for child in symbol.outlined() {
        if open.shows(child) && !symbol.folded {
            children.push(convert(child, open.below()));
        } else {
            folded += 1 + nested(child);
        }
    }
    OutlineSymbol {
        kind: symbol.kind.as_str(),
        name: symbol.name.clone(),
        attrs: symbol.attrs.clone(),
        signature: symbol.signature.clone(),
        start: symbol.span.start,
        end: symbol.span.end,
        children,
        folded,
    }
}

/// All outlined definitions below a symbol.
fn nested(symbol: &Symbol) -> usize {
    symbol.outlined().map(|child| 1 + nested(child)).sum()
}

/// Adds the cost of each level to `costs`.
fn measure(symbols: &[Symbol], level: usize, form: Form, costs: &mut Vec<Level>) {
    for symbol in symbols.iter().filter(|s| !s.detail) {
        if costs.len() <= level {
            costs.resize(level + 1, Level::default());
        }
        if let Some(total) = costs.get_mut(level) {
            let cost = symbol_cost(symbol, level, form);
            // At the top there is nothing to fold a symbol into, so all count as code.
            if symbol.stored && level > 0 {
                total.state.add(cost);
            } else {
                total.code.add(cost);
            }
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
    let escapes = match form {
        Form::Text => 0,
        Form::Json => file.path.matches(['"', '\\']).count(),
    };
    Cost {
        lines: 1,
        bytes: file.path.len() + escapes + labels,
    }
}

/// An upper bound: assumes that nested definitions are folded and counted.
fn symbol_cost(symbol: &Symbol, level: usize, form: Form) -> Cost {
    let attributes: usize = symbol.attrs.iter().map(|a| a.len() + 1).sum();
    let bytes = match form {
        Form::Text => {
            level + attributes + symbol.signature.len() + " 12345-12345  (+12345)\n".len()
        }
        Form::Json => {
            render::json(&convert(symbol, Open::default())).len() + r#","children":[],"#.len()
        }
    };
    Cost { lines: 1, bytes }
}
