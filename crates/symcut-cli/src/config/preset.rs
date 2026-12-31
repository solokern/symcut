//! Named sets of limits and patterns.

use super::{DEFAULTS, Limits};
use clap::ValueEnum;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Preset {
    /// The built-in limits
    Default,
    /// Small answers, and state files, databases and logs are denied
    Strict,
    /// Skips generated Swift and package checkouts
    Ios,
    /// Skips bundles, generated clients and reports
    Web,
    /// Skips generated bindings
    Rust,
    /// Skips generated protocol buffers and environments
    Python,
}

pub(super) struct Contents {
    pub(super) limits: Limits<Option<usize>>,
    pub(super) ignore: &'static [&'static str],
    pub(super) deny: &'static [&'static str],
}

const NO_LIMITS: Limits<Option<usize>> = Limits {
    max_lines: None,
    budget: None,
    depth: None,
    max_refs: None,
    max_file_bytes: None,
    max_files: None,
};

impl Preset {
    pub(super) fn contents(self) -> Contents {
        let ignore = |ignore| Contents {
            limits: NO_LIMITS,
            ignore,
            deny: &[],
        };
        match self {
            Self::Default => Contents {
                limits: DEFAULTS.map(Some),
                ignore: &[],
                deny: &[],
            },
            Self::Strict => Contents {
                limits: Limits {
                    max_lines: Some(150),
                    budget: Some(2_000),
                    depth: None,
                    max_refs: Some(25),
                    max_file_bytes: Some(512 << 10),
                    max_files: Some(20_000),
                },
                ignore: &[],
                deny: &[
                    "*.tfstate",
                    "*.tfstate.*",
                    "*.tfvars",
                    "*.sqlite*",
                    "*.db",
                    "*.dump",
                    "*.har",
                    "*.log",
                ],
            },
            Self::Ios => ignore(&[
                "*.generated.swift",
                "*.pb.swift",
                "SourcePackages/",
                "fastlane/",
                "GeneratedAssetSymbols.swift",
            ]),
            Self::Web => ignore(&[
                "*.min.js",
                "*.bundle.js",
                "*.gen.ts",
                "*.generated.ts",
                "__generated__/",
                "storybook-static/",
                "playwright-report/",
            ]),
            Self::Rust => ignore(&["bindings.rs", "*.pb.rs", "target-*/"]),
            Self::Python => ignore(&["*_pb2.py", "*_pb2.pyi", "*_pb2_grpc.py", "env/", "htmlcov/"]),
        }
    }
}
