#!/usr/bin/env bash
# Measures how the time for an answer grows with the number of files.
#
#   benches/scale.sh            print the table
#   benches/scale.sh --update   also write it into README.md
#
# Needs bash, perl and a release build. Makes up source files in a temporary directory and removes
# them. SIZES sets the numbers of files (default 100 1000 10000), RUNS the samples (default 11).
set -euo pipefail
cd "$(dirname "$0")/.."
readme=$PWD/README.md

symcut=${SYMCUT:-$PWD/target/release/symcut}
[[ -x $symcut ]] || {
  echo "build first: cargo build --release --locked" >&2
  exit 1
}
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
mkdir "$work/bin"
ln -s "$symcut" "$work/bin/symcut"
export PATH="$work/bin:$PATH"
export XDG_CONFIG_HOME="$work/bin" # the user's own settings must not change the numbers
export RUNS=${RUNS:-11}
read -ra sizes <<<"${SIZES:-100 1000 10000}"

# make_up <dir> <files>: about 1.6 kB each, in four languages, 25 to a directory. One in a thousand
# uses `TargetSymbol`.
make_up() {
  perl -MFile::Path=make_path -e '
    use strict;
    my ($top, $files) = @ARGV;
    for my $i (0 .. $files - 1) {
      my $dir = sprintf "%s/packages/team%03d/module%02d", $top, $i / 1000, $i / 25 % 40;
      make_path($dir) if $i % 25 == 0;
      my $use = $i % 1000 == 7 ? "TargetSymbol" : "Other$i";
      my ($end, $text, $mark) = (
        ["ts", "export class Service$i {\n" . join("", map "  load$_(id: string): number {\n    return new $use(id, $_).size;\n  }\n", 1 .. 9) . "}\n", "//"],
        ["rs", "pub struct Store$i;\n\nimpl Store$i {\n" . join("", map "    pub fn get$_(&self, key: &str) -> usize {\n        $use\::new(key, $_).len()\n    }\n", 1 .. 9) . "}\n", "//"],
        ["py", "class Record$i:\n" . join("", map "    def step$_(self, value: int) -> int:\n        return $use(value, $_).count\n\n", 1 .. 9), "#"],
        ["go", "package p\n\ntype Worker$i struct{ Limit int }\n\n" . join("", map "func (w *Worker$i) Run$_(n int) int {\n\treturn $use(n, $_) + w.Limit\n}\n\n", 1 .. 9), "//"],
      )[$i % 4]->@*;
      $text .= "$mark prose that explains the code above\n" while length $text < 1600;
      open my $file, ">", sprintf("%s/file%06d.%s", $dir, $i, $end) or die "$!";
      print $file $text;
    }
  ' "$@"
}

# median <command>: milliseconds, including the start of the process
median() {
  perl -MTime::HiRes=time -e '
    my @ms = map {
      my $start = time;
      system("$ARGV[0] >/dev/null") == 0 or die "failed: $ARGV[0]\n";
      (time - $start) * 1000;
    } 0 .. $ENV{RUNS};
    shift @ms; # the first one may have to wait for the disk
    printf " %.1f |", (sort { $a <=> $b } @ms)[@ms / 2];
  ' "$1"
}

commands=(
  'symcut outline .'
  'symcut outline . --budget 4000'
  'symcut outline --files-from - <changed.txt'
  'symcut slice packages/team000/module00/file000001.rs Store1.get3'
  'symcut refs TargetSymbol'
  'symcut refs TargetSymbol --files-from - <changed.txt'
)

# Each size is measured before the next one is written: a system that is still busy indexing 100,000
# new files would slow down the smaller sizes.
table() {
  local size i head='| Command |' line='|---|' rows=()
  for i in "${!commands[@]}"; do rows[i]="| \`${commands[i]}\` |"; done
  for size in "${sizes[@]}"; do
    head+=" $size files |"
    line+='--:|'
    mkdir "$work/$size"
    make_up "$work/$size" "$size"
    printf 'packages/team000/module00/file%06d.%s\n' 0 ts 1 rs 2 py 3 go 4 ts 5 rs 6 py 7 go 8 ts 9 rs \
      >"$work/$size/changed.txt"
    for i in "${!commands[@]}"; do rows[i]+=$(cd "$work/$size" && median "${commands[i]}"); done
  done
  printf '%s\n' "$head" "$line" "${rows[@]}" ''
  echo "Median milliseconds of $RUNS runs on $(uname -s) $(uname -m), including the start of the process." \
    "The files are made up, about 1.6 kB each. \`changed.txt\` names ten of them."
}

result=$(table)
echo "$result"
if [[ ${1:-} == --update ]]; then
  RESULT=$result perl -0pi -e '
    s/(<!-- scale:start -->\n).*?(<!-- scale:end -->)/$1$ENV{RESULT}\n$2/s
      or die "README.md has no scale markers\n";
  ' "$readme"
fi
