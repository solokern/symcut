#!/usr/bin/env bash
# Measures what a reader pays for an answer: with cat or grep, and with symcut.
#
#   benches/run.sh            print the table
#   benches/run.sh --update   also write it into README.md
#
# Needs bash, perl and a release build. RUNS sets the samples per command (default 31).
set -euo pipefail
cd "$(dirname "$0")/.."
readme=$PWD/README.md

symcut=${SYMCUT:-$PWD/target/release/symcut}
[[ -x $symcut ]] || {
  echo "build first: cargo build --release --locked" >&2
  exit 1
}
bin=$(mktemp -d)
trap 'rm -r "$bin"' EXIT
ln -s "$symcut" "$bin/symcut"
export PATH="$bin:$PATH"
export XDG_CONFIG_HOME="$bin" # the user's own settings must not change the numbers
export RUNS=${RUNS:-31}
cd crates/symcut-core

# row <question> <command without symcut> <command with symcut>
row() {
  perl -MTime::HiRes=time -e '
    use strict;
    my ($question, @commands) = @ARGV;
    my @output = map { my $out = `$_`; $? == 0 or die "failed: $_\n"; $out } @commands;
    my @ms = ([], []);
    # Taking turns spreads any noise from the machine over both.
    for (1 .. $ENV{RUNS}) {
      for my $i (0, 1) {
        my $start = time;
        system("$commands[$i] >/dev/null") == 0 or die "failed: $commands[$i]\n";
        push @{$ms[$i]}, (time - $start) * 1000;
      }
    }
    sub thousands { my $n = reverse shift; $n =~ s/(\d{3})(?=\d)/$1,/g; return scalar reverse $n }
    for my $i (0, 1) {
      my $bytes = length $output[$i];
      my @sorted = sort { $a <=> $b } @{$ms[$i]};
      my $saved = sprintf "**%.0f%%**", 100 * (1 - $bytes / length $output[0]);
      (my $shown = $commands[$i]) =~ s/\|/\\|/g;
      printf "| %s | `%s` | %s | %s | %s | %.1f | %s |\n",
        $i ? "" : $question, $shown, thousands($output[$i] =~ tr/\n//), thousands($bytes),
        thousands(int(($bytes + 3) / 4)), $sorted[@sorted / 2], $i ? $saved : "";
    }
  ' "$@"
}

table() {
  local all="find src -name '*.rs' -exec cat {} +"
  echo '| Question | Command | Lines | Bytes | Tokens | Median ms | Saved |'
  echo '|---|---|--:|--:|--:|--:|--:|'
  row 'What does this library define?' "$all" 'symcut outline src'
  row 'The same, in 1,000 tokens' "$all" 'symcut outline src --budget 1000'
  cd src
  row 'What is in this Rust file?' 'cat workspace.rs' 'symcut outline workspace.rs'
  row 'How does this method work?' 'cat workspace.rs' 'symcut slice workspace.rs Workspace.resolve'
  row 'Which functions use this type?' 'grep -rlw Skipped . | xargs cat' 'symcut refs Skipped'
  row 'Which lines mention this type?' 'grep -rnw Skipped .' 'symcut refs Skipped'
  cd ../tests/fixtures
  row 'What is in this Swift file?' 'cat InventoryStore.swift' 'symcut outline InventoryStore.swift'
  row 'How does this method work?' 'cat InventoryStore.swift' \
    'symcut slice InventoryStore.swift InventoryStore.reserve'
  row 'What is in this TypeScript file?' 'cat api-client.ts' 'symcut outline api-client.ts'
  row 'What is in this Go file?' 'cat scheduler.go' 'symcut outline scheduler.go'
  row 'What is in this Python file?' 'cat pipeline.py' 'symcut outline pipeline.py'
  echo
  echo "symcut $(symcut --version | cut -d ' ' -f 2) on $(uname -s) $(uname -m)." \
    "Tokens are bytes ÷ 4. Times are medians of $RUNS runs and include starting the process."
}

result=$(table)
echo "$result"
if [[ ${1:-} == --update ]]; then
  RESULT=$result perl -0pi -e '
    s/(<!-- bench:start -->\n).*?(<!-- bench:end -->)/$1$ENV{RESULT}\n$2/s
      or die "README.md has no bench markers\n";
  ' "$readme"
fi
