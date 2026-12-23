# Threat Model Documentation

This document explains the threat model structure, how to use it for audits, and how to maintain it as the contract evolves.

## Overview

The threat model is a comprehensive security analysis of the Escrow contract that maps:

1. **Adversaries** (§1 of threat-model.md): Four threat actors — rogue admin, hostile SME, non-paying investor, malicious token
2. **STRIDE categories** (§2): Spoofing, tampering, repudiation, information disclosure, DoS, privilege escalation
3. **Every entrypoint** (§3): 118 public functions analyzed for threat vectors, mitigations, and test coverage
4. **Attack vectors by adversary** (§4): Specific impact, recovery paths, and time windows for each threat actor

## Key Documents

| Document | Purpose | Audience |
|----------|---------|----------|
| [`docs/arch/threat-model.md`](./arch/threat-model.md) | Complete threat analysis with per-entrypoint table | Auditors, threat researchers, architects |
| [`docs/escrow-security-checklist.md`](./escrow-security-checklist.md) | Quick-reference checklist (links to threat model for details) | Developers, ops, compliance |
| [`docs/audit-handoff-escrow.md`](./audit-handoff-escrow.md) | Audit bundle with invariants and known limitations (links to threat model) | Auditors, compliance officers |
| [`docs/adr/ADR-002-auth-boundaries.md`](./adr/ADR-002-auth-boundaries.md) | Authorization design decisions | Architects, security leads |
| [`docs/escrow-legal-hold.md`](./escrow-legal-hold.md) | Legal hold state machine and failure modes | Operators, compliance |
| [`docs/DEPLOYER_SECURITY.md`](./DEPLOYER_SECURITY.md) | Admin threat model and deployment checklist | Deployers, governance |

## Understanding the Threat Model

### Section 1: Adversary Model

Defines four threat actors and their capabilities:

- **Rogue Admin:** Can authorize any `admin`-gated entrypoint (legal hold, maturity updates, etc.). Primary risk: indefinite fund freeze. Mitigation: governed admin (multisig).
- **Hostile SME:** Can authorize `settle()` and `withdraw()` before maturity. Risk: early liquidity pull. Mitigation: maturity enforcement.
- **Non-Paying Investor:** Can call `fund()` from multiple accounts or exceed per-account caps. Risk: Sybil attack on investor cap. Mitigation: cap and floor guards.
- **Malicious Token:** Can manipulate balances, skip transfers, or trigger callbacks. Risk: accounting corruption, stray transfers. Mitigation: pre/post balance delta checks.

### Section 2: STRIDE Categories

Maps security risks to standard threat categories:

- **Spoofing** (§2.1): Host-enforced auth prevents.
- **Tampering** (§2.2): Role-based guards and write-once keys prevent state corruption.
- **Repudiation** (§2.3): Events are on-chain; no denial possible.
- **Information Disclosure** (§2.4): Contract data is public; no confidential data.
- **Denial of Service** (§2.5): Legal hold can freeze indefinitely (mitigation: governed admin).
- **Elevation of Privilege** (§2.6): Role separation and no transitive granting prevent escalation.

### Section 3: Entrypoint Threat Analysis

**Three subsections:**

#### 3.1–3.14: Core Security Entrypoints (41 functions)

Each row in the tables contains:

| Column | Meaning |
|--------|---------|
| **Function** | Entrypoint name |
| **Type** | M (mutating) or R (read-only) |
| **Authorized by** | Role required for `require_auth()` |
| **Adversary** | Primary threat actor |
| **Threat vector** | How the adversary attacks |
| **Mitigation** | On-chain guard or invariant that blocks the attack |
| **Test file::function** | Test that pins the mitigation; used to verify the fix is in place |

**Example row (from §3.3 Funding):**

| `fund` | M | `investor` | Rogue Admin | Fund while legal hold is active | Legal hold gate: code 102 (`LegalHoldActive`) | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_fund` |

**How to use this:**

- **For audit reviews:** Cross-reference audit findings to the row for that entrypoint. Verify the mitigation is implemented and the test is passing.
- **For threat hunting:** Pick an adversary, then scan the rows for that adversary to find all attack vectors and mitigations.
- **For test coverage:** Use the test file and function name to verify that the mitigation is tested.

#### 3.15: Utility Functions (77 functions)

Listed by category (tracing, yield, governance, etc.); no security vectors identified because they are either read-only or carry no invariant-violation risk.

### Section 4: Threat Summary by Adversary

Organized as a table per adversary with:

| Column | Meaning |
|--------|---------|
| **Capability** | What the adversary can do |
| **Impact** | Consequence if unmitigated |
| **Mitigations** | On-chain guards and design patterns |
| **Recovery** | How operators recover if the threat is exploited |

**Example (Rogue Admin / Legal Hold):**

| Capability | Impact | Mitigations | Recovery |
|---|---|---|---|
| **Legal hold** | Indefinitely freeze fund/settle/withdraw/claim/sweep | No on-chain expiry | Rotate admin via `propose_admin` + `accept_admin`, then `clear_legal_hold` |

## Cross-Reference Index (Section 5)

Maps each threat vector (T-AUTH-001, T-CAP-001, etc.) to the test file(s) that pin the mitigation.

**Usage:** If a test file is renamed or deleted, the threat model will help you locate the corresponding threat vector and understand what needs to be re-tested.

## Coverage Validation

### Automated Check

A CI step ensures every public entrypoint in `escrow/src/contract.rs` is documented in the threat model:

```bash
./scripts/validate-threat-model-coverage.sh
```

**Output:**
```
Extracting public functions from /workspaces/KARIS-KY/escrow/src/contract.rs...
  Found 118 public functions
Extracting documented functions from /workspaces/KARIS-KY/docs/arch/threat-model.md...
  Found 229 documented functions

✓ All 118 public functions are documented in the threat model
```

**Failure path:** If a new entrypoint is added to `contract.rs` and not documented in the threat model, the check fails:

```
✗ Threat model coverage gap: 1 function missing

Missing from threat model:
  - new_function

Action: Add these functions to docs/arch/threat-model.md § 3.x tables
```

### CI Integration

The check runs as part of the GitHub Actions CI workflow (`.github/workflows/ci.yml`) and blocks merges if any entrypoint is missing from the threat model.

## Maintaining the Threat Model

### When Adding a New Entrypoint

1. Add the function to `escrow/src/contract.rs` with appropriate `require_auth()` guards.
2. Categorize the entrypoint (funding, settlement, admin power, etc.) and add it to the corresponding §3.x subsection in `threat-model.md`.
3. Fill in each column:
   - **Function:** Name
   - **Type:** M or R
   - **Authorized by:** Role checked via `require_auth()`
   - **Adversary:** Primary threat actor
   - **Threat vector:** How they attack
   - **Mitigation:** Guard or invariant that blocks them
   - **Test file::function:** Test that verifies the mitigation
4. Add a test case to the appropriate test file (e.g., `escrow/src/tests/admin.rs`).
5. Run the coverage validator to confirm:
   ```bash
   ./scripts/validate-threat-model-coverage.sh
   ```
6. Commit both the entrypoint and the threat model entry.

### When Modifying an Existing Entrypoint

1. Update the threat model row if the guard, authorization, or threat vector changes.
2. Update or add the corresponding test.
3. Run the coverage validator (should still pass).

### When Removing an Entrypoint (Rare)

1. Delete the row(s) from the threat model §3.x tables.
2. Remove the test(s).
3. Run the coverage validator (should still pass).

## Examples: Tracing a Threat to a Test

### Example 1: Legal Hold DoS

**Find the threat:**
1. Open `threat-model.md` § 4.1 "Rogue Admin Impact"
2. Find the row: "Legal hold can freeze operations indefinitely…"

**Find the test:**
1. Follow the link to `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_all_operations`
2. This test verifies that legal hold blocks fund, settle, withdraw, claim, and sweep

**Verify the mitigation:**
1. Open `escrow/src/lib.rs` and search for `LegalHold` checks
2. Confirm that every blocked entrypoint has a guard like `ensure(!get_legal_hold(env), LegalHoldActive)`

### Example 2: Sybil Attack on Investor Cap

**Find the threat:**
1. Open `threat-model.md` § 3.3 "Funding Phase"
2. Find the row: `fund` → Adversary "Non-Paying Investor" → Threat "Call multiple times from different addresses to exceed unique-cap"

**Find the test:**
1. Follow `escrow/src/tests/integration.rs::test_max_unique_investors_cap_enforced`
2. This test calls `fund()` from N+1 addresses when the cap is N, verifying the (N+1)th call fails

**Verify the mitigation:**
1. Open `escrow/src/lib.rs` and search for `UniqueFunderCount`
2. Confirm: `ensure(unique_funder_count + 1 <= max_unique_investors_cap, ...)`

## Audit Procedures

**For external auditors using this threat model:**

1. **Scope:** All 118 public functions across §3.1–§3.15.
2. **Core audit:** §3.1–§3.14 (41 security-critical entrypoints). Verify:
   - Authorization guard is present and correct
   - Mitigation (guard/invariant) blocks the threat
   - Test exists and is passing
3. **Utility review:** §3.15 (77 functions). Spot-check for unintended side effects.
4. **Adversary review:** §4. For each threat actor, verify no unmitigated attack paths exist.
5. **Coverage check:** Run `scripts/validate-threat-model-coverage.sh` to confirm all functions are documented.
6. **Test suite:** Run the full test suite and spot-check the tests mentioned in §5 (Cross-Reference Index).

## Known Limitations and Future Work

See `threat-model.md` § 9 for a detailed list. Key limitations:

- **Legal hold has no on-chain expiry** (requires governed admin; no on-chain fix)
- **Maturity extension governance** (issue #241: requires guardian approval or delay)
- **Attestation digests not verified on-chain** (by design; external verification required)
- **Formal verification** (out of scope; future work)

---

**Questions?** Contact the security team or file an issue in the repository.
