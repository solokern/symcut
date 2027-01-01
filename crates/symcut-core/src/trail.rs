//! Follows paths on the disk one name at a time, and remembers what was there.
//!
//! A list can name one directory in every line, or a hundred times in a single one, as in
//! `a/../a/../b.rs`. Each place is looked up once, whatever leads there. So the time for a path grows
//! with its length, and not with how often it goes through the same directories.

use crate::{
    Result, Workspace,
    names::normalize,
    policy::{InvalidRules, Local},
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// The rules that hold in a directory, outermost first.
pub(crate) type Rules = Arc<[Arc<Local>]>;

/// Where a path leads.
#[derive(Debug)]
pub(crate) struct Trail {
    /// Without symlinks, and spelled as the system does. Where nothing is, the last directory that was
    /// reached and the rest by name.
    pub(crate) place: PathBuf,
    pub(crate) exists: bool,
    pub(crate) is_dir: bool,
    /// A symlink was met below the workspace directory, or one leads into the workspace past its top.
    /// Links above the workspace do not count: `/tmp/app` may be another name for the workspace
    /// `/private/tmp/app`.
    pub(crate) is_linked: bool,
}

/// What was found out about the disk so far. Kept for a moment only, because the disk may change.
#[derive(Debug)]
pub(crate) struct Known<'a> {
    workspace: &'a Workspace,
    /// The first one is `/`.
    places: Vec<Place>,
    /// The workspace directory.
    root: usize,
}

const TOP: usize = 0;

/// A file or directory that exists.
#[derive(Debug)]
struct Place {
    /// Goes through no symlink. The names are spelled as somebody asked for them.
    path: PathBuf,
    /// As the system spells it, once somebody wanted to know.
    real: Option<PathBuf>,
    /// The directory around it. The top is inside itself.
    parent: usize,
    is_dir: bool,
    names: HashMap<OsString, Step>,
    rules: Option<Result<Rules, InvalidRules>>,
}

/// What is behind a name.
#[derive(Clone, Copy, Debug)]
enum Step {
    Nothing,
    Place(usize),
    /// A symlink, and where it leads unless it is broken.
    Link(Option<usize>),
}

impl<'a> Known<'a> {
    pub(crate) fn new(workspace: &'a Workspace) -> Self {
        let top = Place {
            path: PathBuf::from("/"),
            real: None,
            parent: TOP,
            is_dir: true,
            names: HashMap::new(),
            rules: None,
        };
        let mut known = Self {
            workspace,
            places: vec![top],
            root: TOP,
        };
        known.root = known.learn(workspace.root(), true).unwrap_or(TOP);
        known
    }

    /// Follows an absolute path as the system would, through links too, and tells if there were any.
    /// Nothing is behind a file, not even `..`.
    pub(crate) fn follow(&mut self, path: &Path) -> Trail {
        let workspace = self.workspace;
        let mut rest = path.components();
        let (mut at, mut is_inside, mut is_linked) = (TOP, false, false);
        if let Some(last) = workspace.entrance(path) {
            let _ = rest.nth(last);
            (at, is_inside) = (self.root, true);
        }
        let exists = loop {
            let ahead = rest.clone();
            let step = match rest.next() {
                None => break true,
                Some(Component::Normal(name)) => self.look(at, name),
                Some(Component::ParentDir) => self.step_out(at),
                Some(_) => continue,
            };
            is_linked |= is_inside && matches!(step, Step::Link(_));
            let (Step::Place(to) | Step::Link(Some(to))) = step else {
                rest = ahead;
                break false;
            };
            at = to;
            is_inside = is_inside || self.real(at) == Some(workspace.root());
        };
        let (place, exists) = match self.real(at) {
            Some(real) if exists => (real.to_path_buf(), true),
            Some(real) => (normalize(&real.join(rest.as_path())), false),
            None => (normalize(path), false),
        };
        Trail {
            place,
            exists,
            is_dir: exists && self.is_dir(at),
            is_linked: is_linked || !is_inside,
        }
    }

    /// The rules of the directories between the workspace and `path`, an absolute one without links.
    /// The workspace directory and `path` itself are not among them.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRules`](crate::Error::InvalidRules), also for a directory that may not be
    /// entered.
    pub(crate) fn rules_above(&mut self, path: &Path) -> Result<Rules> {
        let mut rules = Rules::default();
        let below = path.strip_prefix(self.workspace.root());
        if self.workspace.policy.local_file().is_none() || below.is_err() {
            return Ok(rules);
        }
        let mut names = below.unwrap_or(path).components();
        let _ = names.next_back();
        let mut at = self.root;
        for name in names {
            // Below a file or a missing directory there is nothing, and links are not followed.
            match self.look(at, name.as_os_str()) {
                Step::Place(next) if self.is_dir(next) => at = next,
                _ => break,
            }
            rules = self.rules_in(at, &rules)?;
        }
        Ok(rules)
    }

    /// The rules in a directory, when `above` holds around it.
    fn rules_in(&mut self, at: usize, above: &Rules) -> Result<Rules, InvalidRules> {
        let workspace = self.workspace;
        let Some(place) = self.places.get_mut(at) else {
            return Ok(Rules::clone(above));
        };
        let rules = place.rules.get_or_insert_with(|| {
            let shown = workspace.shown(&place.path);
            let own = workspace.policy.rules_of(&place.path, &shown)?;
            Ok(match own {
                Some(own) => above.iter().cloned().chain([own]).collect(),
                None => Rules::clone(above),
            })
        });
        rules.clone()
    }

    fn is_dir(&self, at: usize) -> bool {
        self.places.get(at).is_some_and(|place| place.is_dir)
    }

    fn real(&mut self, at: usize) -> Option<&Path> {
        let place = self.places.get_mut(at)?;
        if place.real.is_none() {
            place.real = fs::canonicalize(&place.path).ok();
        }
        place.real.as_deref()
    }

    fn step_out(&self, at: usize) -> Step {
        let place = self.places.get(at).filter(|place| place.is_dir);
        place.map_or(Step::Nothing, |place| Step::Place(place.parent))
    }

    fn look(&mut self, at: usize, name: &OsStr) -> Step {
        let Some(place) = self.places.get(at).filter(|place| place.is_dir) else {
            return Step::Nothing;
        };
        if let Some(step) = place.names.get(name) {
            return *step;
        }
        let path = place.path.join(name);
        let step = match fs::symlink_metadata(&path) {
            // Also for a path that is too long. Not remembered, since there is no end of names for what
            // is not there, and a path ends with the first of them.
            Err(_) => return Step::Nothing,
            Ok(meta) if meta.is_symlink() => {
                let real = fs::canonicalize(&path).ok();
                Step::Link(real.and_then(|real| self.learn(&real, real.is_dir())))
            }
            Ok(meta) => Step::Place(self.add(at, path, meta.is_dir())),
        };
        if let Some(place) = self.places.get_mut(at) {
            place.names.insert(name.to_owned(), step);
        }
        step
    }

    /// Takes the word of the system that no link is on the way to `path`.
    fn learn(&mut self, path: &Path, is_dir: bool) -> Option<usize> {
        let mut at = TOP;
        let mut names = path.iter().skip(1).peekable();
        while let Some(name) = names.next() {
            let is_dir = is_dir || names.peek().is_some();
            let place = self.places.get(at)?;
            at = match place.names.get(name) {
                Some(Step::Place(next)) => *next,
                // It was something else a moment ago.
                Some(_) => return None,
                None => {
                    let next = self.add(at, place.path.join(name), is_dir);
                    let place = self.places.get_mut(at)?;
                    place.names.insert(name.to_owned(), Step::Place(next));
                    next
                }
            };
        }
        Some(at)
    }

    fn add(&mut self, parent: usize, path: PathBuf, is_dir: bool) -> usize {
        self.places.push(Place {
            path,
            real: None,
            parent,
            is_dir,
            names: HashMap::new(),
            rules: None,
        });
        self.places.len() - 1
    }
}
