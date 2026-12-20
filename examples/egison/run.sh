#!/usr/bin/env bash
#
# Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
# See LICENSE file for details.
#
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
#
# Typecheck the whole Egison slice, then run the differential conformance
# suite. Each rule is linked with its own runner in a fresh JIT process
# because the generated modules export the same symbols. The suite runs twice:
# once as written, and once with the certified E7.1 rewrite applied to a
# scratch copy of FockOrderRunner.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

export LD_LIBRARY_PATH="$root:$root/safestos/cranelift/target/release${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

core="stdlib/egison/Core.aui,stdlib/egison/Core.aum"
producer="stdlib/egison/Producer.aui,stdlib/egison/Producer.aum"
rules=(AdjacentPair ListPairs ListSplits MultisetCons MultisetHead MultisetPairs MultisetEqlPairs UnorderedPair SetPairs SetEvenPairs SetLogicPairs SetValuePairs UserPairAdjacent UserPairFree UserPairFilterFirst TwinPrime SexyPrime)
matcher="examples/egison/UserPairMatcher.aui,examples/egison/UserPairMatcher.aum"

echo "# typecheck the seventeen rules together (no JIT, type-level only)"
sources=("$core" "$producer" "$matcher")
for rule in "${rules[@]}"; do
    sources+=("stdlib/egison/rules/$rule.aui,stdlib/egison/rules/$rule.aum")
done
./austral compile "${sources[@]}" --target-type=tc

echo "# typecheck the minimal JIT entry point"
./austral compile "$core" "$producer" \
    stdlib/egison/rules/AdjacentPair.aui,stdlib/egison/rules/AdjacentPair.aum \
    examples/egison/AdjacentPairJit.aui,examples/egison/AdjacentPairJit.aum \
    --target-type=tc

echo "# differential conformance (seventeen rule processes, then the editor-golden replay)"
scripts/egison-conformance

echo "# the same cases with the E7.1 certified rewrite applied to a scratch copy"
# `0 - 1` becomes `-1` at three sites in FockOrderRunner; the ordered results
# must agree with the unrewritten run above (PLAN_egison.md E7.1).
EGISON_CERTIFIED_REWRITES=1 scripts/egison-conformance
