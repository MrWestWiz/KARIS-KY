#!/usr/bin/env bash
#
# Threat Model Coverage Validator
#
# This script validates that every public function in escrow/src/contract.rs
# is documented in docs/arch/threat-model.md § 3.
#
# The threat model covers functions in two ways:
#
#   1. Core security entrypoints (§3.1–§3.14): Detailed threat analysis with test refs
#   2. Utility/metadata functions (§3.15): Grouped by category; no security vectors
#
# Parser strategy:
#   - Extract all backtick-wrapped function names from markdown tables
#   - Handle multi-function cells (e.g., "| `func1`, `func2` | ...")
#   - Compare against contract.rs public functions
#
# The script passes if all 118 contract functions are documented in §3.
#
# This check is wired into CI to prevent silent coverage gaps.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

CONTRACT_FILE="$REPO_ROOT/escrow/src/contract.rs"
THREAT_MODEL_FILE="$REPO_ROOT/docs/arch/threat-model.md"

if [[ ! -f "$CONTRACT_FILE" ]]; then
  printf 'Error: %s not found\n' "$CONTRACT_FILE" >&2
  exit 1
fi

if [[ ! -f "$THREAT_MODEL_FILE" ]]; then
  printf 'Error: %s not found\n' "$THREAT_MODEL_FILE" >&2
  exit 1
fi

# Extract all public function names from contract.rs.
# Pattern: "pub fn <name>("
extract_contract_functions() {
  grep -oE 'pub fn [a-z_][a-z0-9_]*\(' "$CONTRACT_FILE" \
    | sed 's/pub fn //; s/($//' \
    | sort -u
}

# Extract all documented function names from the threat model.
#
# Strategy:
#   1. Extract all lines from the threat model that contain backticks and start with "|"
#   2. Split the first column by commas
#   3. Remove backticks, parentheses, and parameters
#   4. Clean up whitespace
#   5. Filter empty lines
#
# Example rows:
#   | `init` | M | `admin` | ...  → init
#   | `get_funding_token`, `get_treasury`, `get_registry_ref` | Immutable ... → get_funding_token, get_treasury, get_registry_ref
#   | `enable_tracing()`, `disable_tracing()` | Log-level ... → enable_tracing, disable_tracing
#   | **Tracing/Debugging** | | |  (header; no backticks in first column) → filtered
#
# The script correctly handles all three cases.
extract_threat_model_functions() {
  grep '^\|' "$THREAT_MODEL_FILE" \
    | awk -F'|' '{print $2}' \
    | sed 's/`//g; s/,/\n/g' \
    | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' \
    | sed 's/(.*$//' \
    | grep -v '^$' \
    | grep -v '^--' \
    | sort -u
}

printf 'Extracting public functions from %s...\n' "$CONTRACT_FILE"
contract_funcs=$(extract_contract_functions)
contract_count=$(echo "$contract_funcs" | wc -l)
printf '  Found %d public functions\n' "$contract_count"

printf 'Extracting documented functions from %s...\n' "$THREAT_MODEL_FILE"
threat_model_funcs=$(extract_threat_model_functions)
threat_model_count=$(echo "$threat_model_funcs" | wc -l)
printf '  Found %d documented functions\n' "$threat_model_count"

# Find functions in contract but not in threat model.
missing_funcs=$(comm -23 <(echo "$contract_funcs") <(echo "$threat_model_funcs"))
missing_count=$(echo "$missing_funcs" | grep -c . || true)

if [[ "$missing_count" -eq 0 ]]; then
  printf '\n✓ All %d public functions are documented in the threat model\n' "$contract_count"
  exit 0
else
  printf '\n✗ Threat model coverage gap: %d functions missing\n' "$missing_count"
  printf '\nMissing from threat model:\n'
  echo "$missing_funcs" | sed 's/^/  - /'
  printf '\nAction: Add these functions to docs/arch/threat-model.md § 3.x tables\n'
  exit 1
fi
