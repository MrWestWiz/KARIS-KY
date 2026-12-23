# ADR-006: Treasury Dust Sweep and Token Safety

**Status:** Accepted  
**Date:** 2026-03-28  
**Updated:** 2026-05-28 — liability floor invariant; 2026-12 — decimals-aware ceiling (#1041)  
**Refs:** `escrow/src/lib.rs` — `sweep_terminal_dust`, `refund`, `DataKey::FundingToken`, `DataKey::Treasury`, `DataKey::DistributedPrincipal`; `escrow/src/external_calls.rs` — `transfer_funding_token_with_balance_checks`; `escrow/src/constants.rs` — `MAX_DUST_SWEEP_AMOUNT`, `DUST_SWEEP_POLICY_PERMILLE`, `dust_sweep_ceiling_for_decimals`

---

## Context

After settlement or withdrawal, small residual token balances (rounding dust, stray transfers) may remain in the contract. A recovery path is needed that cannot be abused to drain live principal.

The original design relied on off-chain reconciliation to ensure sweeps only touched true dust. This left an on-chain gap: nothing prevented the treasury from sweeping tokens that were still owed to unredeemed investors in a cancelled escrow.

A second gap was identified later (issue #1041): `MAX_DUST_SWEEP_AMOUNT` is a raw integer constant that ignores the funding token's decimals. The same 100 000 000 base-unit ceiling means 10 USDC for a 7-decimal token but 100 000 000 whole tokens for a 0-decimal asset, making the bound either trivially restrictive or dangerously loose depending on the asset.

## Decision

`sweep_terminal_dust(amount)` transfers `min(amount, balance, effective_ceiling)` of the bound funding token to the immutable treasury address. Guards:

1. `status` must be `2` (settled), `3` (withdrawn), or `4` (cancelled) — open/funded escrows are rejected.
2. `amount <= effective_ceiling` — where `effective_ceiling` is computed from cached token decimals (see below).
3. Legal hold blocks the sweep.
4. Treasury auth required.
5. **Liability floor:** the sweep is rejected if it would reduce the contract balance below outstanding investor liabilities (cancelled-state only).

### Decimals-aware ceiling (issue #1041)

The effective ceiling is computed at sweep time from the `TokenMetadataCache` (populated at `init` and updatable via `revalidate_token_cache`):

```text
scaled_unit       = 10 ^ decimals
policy_ceiling    = scaled_unit / DUST_SWEEP_POLICY_PERMILLE   (1 000, integer division)
effective_ceiling = min(policy_ceiling, MAX_DUST_SWEEP_AMOUNT)
```

**Numeric examples:**

| Token | Decimals | scaled_unit | policy_ceiling | effective_ceiling |
|---|---|---|---|---|
| Stellar USDC | 7 | 10 000 000 | 10 000 | 10 000 |
| 6-decimal (EVM-style) | 6 | 1 000 000 | 1 000 | 1 000 |
| 12-decimal (high-precision) | 12 | 1 000 000 000 000 | 1 000 000 000 | 100 000 000 (backstop) |
| 0-decimal asset | 0 | 1 | 0 → backstop | 100 000 000 |
| 1-decimal asset | 1 | 10 | 0 → backstop | 100 000 000 |
| Overflow (decimals ≥ 39) | ≥ 39 | overflow → None | backstop | 100 000 000 |

**Hostile-value safety:** very low decimals (0–2) produce a zero result via integer division; the function returns `MAX_DUST_SWEEP_AMOUNT` as a floor. Overflow (`decimals >= 39`) is handled via `i128::checked_pow` returning `None`; the function also returns the backstop. In all cases the effective ceiling is strictly positive and at most `MAX_DUST_SWEEP_AMOUNT`.

**Fallback:** when no `TokenMetadataCache` is stored (escrow deployed before the cache feature), the function uses `MAX_DUST_SWEEP_AMOUNT` directly, preserving backward compatibility with existing deployments.

### Liability floor invariant

The floor only applies in **cancelled (status 4)** escrows, where `refund` is the on-chain redemption path. In settled (2) and withdrawn (3) states, disbursement is off-chain and `distributed_principal` stays `0`, so the floor is not applicable.

```
outstanding = funded_amount - distributed_principal
assert balance - sweep_amt >= outstanding   [only when status == 4]
```

`DataKey::DistributedPrincipal` is a running total incremented atomically by `refund` each time an investor's principal is returned. This makes the invariant computable on-chain without iterating over all investor addresses.

All token transfers go through `external_calls::transfer_funding_token_with_balance_checks`, which:
- Records sender and recipient balances before the transfer.
- Calls `token.transfer`.
- Asserts sender decreased by exactly `amount` and recipient increased by exactly `amount`.

This catches fee-on-transfer tokens and malicious implementations at the host boundary (safe failure via panic).

## Consequences

- Only the configured SEP-41 funding token can be swept; other assets sent to the contract are untouched.
- The effective sweep ceiling scales with token decimals, preventing the constant from being trivially restrictive for high-decimal tokens or dangerously loose for low-decimal ones.
- `MAX_DUST_SWEEP_AMOUNT` is now only a backstop; tuning it off-chain is less critical because the decimals-aware policy already adapts to the asset.
- Existing escrows without a `TokenMetadataCache` (pre-feature deployments) fall back to the old `MAX_DUST_SWEEP_AMOUNT` behaviour unchanged.
- Soroban does not allow classic EVM-style synchronous reentrancy, but the pre/post balance check still catches non-standard token economics.
- `DataKey::DistributedPrincipal` is an additive key (absent ⇒ `0`), backward-compatible per ADR-007.

## Rejected alternatives

- **Keep `MAX_DUST_SWEEP_AMOUNT` as the sole ceiling:** leaves the ceiling decimals-unaware and forces off-chain configuration to compensate — the exact problem raised in issue #1041.
- **Replace `MAX_DUST_SWEEP_AMOUNT` entirely:** removing the absolute backstop makes the ceiling unbounded for extreme decimals (overflow path). The backstop is a necessary safety net.
- **Store a separate sweep-ceiling key:** adds storage overhead; computing it from the already-cached decimals is cheaper and consistent with the existing cache model.
- **Unrestricted sweep in any state:** would allow draining live principal as "dust."
- **Admin auth on sweep instead of treasury:** admin and treasury are separate roles by design; conflating them reduces separation of concerns.

## Test Coverage

Decimals-aware ceiling tests live in `escrow/src/tests/dust_sweep_ceiling.rs`:

| Test name | What it checks | Expected result |
|-----------|---------------|-----------------|
| `ceiling_for_7_decimal_token_is_permille_of_unit` | 7-decimal ceiling = 10 000 | Passes |
| `ceiling_for_typical_stellar_assets` | 6, 4, 12 decimals | Passes |
| `ceiling_for_zero_decimals_falls_back_to_backstop` | 0 decimals -> backstop | Passes |
| `ceiling_for_one_decimal_falls_back_to_backstop` | 1 decimal -> backstop | Passes |
| `ceiling_for_two_decimals_falls_back_to_backstop` | 2 decimals -> backstop | Passes |
| `ceiling_for_three_decimals_is_one_base_unit` | 3 decimals = 1 base unit | Passes |
| `ceiling_for_hostile_huge_decimals_falls_back_to_backstop` | decimals 39, u32::MAX | Passes |
| `ceiling_is_always_at_most_max_dust_sweep_amount` | Property: ceil <= backstop | Passes |
| `ceiling_is_always_positive` | Property: ceil > 0 | Passes |
| `sweep_accepted_at_exact_ceiling_7_decimals` | Boundary: sweep == ceiling | Passes |
| `sweep_rejected_at_ceiling_plus_one_7_decimals` | Boundary: sweep == ceiling+1 | Error 32 |
| `sweep_accepted_at_exact_ceiling_6_decimals` | Boundary: 6-decimal ceiling | Passes |
| `sweep_rejected_at_ceiling_plus_one_6_decimals` | Boundary: 6-decimal ceiling+1 | Error 32 |
| `sweep_ceiling_for_zero_decimals_is_backstop` | 0-decimal backstop sweep | Passes |
| `sweep_ceiling_for_zero_decimals_rejects_above_backstop` | 0-decimal above backstop | Error 32 |
| `sweep_ceiling_for_huge_decimals_is_backstop` | 50-decimal backstop sweep | Passes |
| `sweep_ceiling_for_huge_decimals_rejects_above_backstop` | 50-decimal above backstop | Error 32 |
| `sweep_without_cache_uses_absolute_backstop` | No cache -> backstop applies | Passes + Error 32 |

Liability floor tests live in `escrow/src/tests/external_calls.rs` (unchanged from prior release).

**Status:** Accepted  
**Date:** 2026-03-28  
**Updated:** 2026-05-28 — liability floor invariant  
**Refs:** `escrow/src/lib.rs` — `sweep_terminal_dust`, `refund`, `DataKey::FundingToken`, `DataKey::Treasury`, `DataKey::DistributedPrincipal`; `escrow/src/external_calls.rs` — `transfer_funding_token_with_balance_checks`

---

## Context

After settlement or withdrawal, small residual token balances (rounding dust, stray transfers) may remain in the contract. A recovery path is needed that cannot be abused to drain live principal.

The original design relied on off-chain reconciliation to ensure sweeps only touched true dust. This left an on-chain gap: nothing prevented the treasury from sweeping tokens that were still owed to unredeemed investors in a cancelled escrow.

## Decision

`sweep_terminal_dust(amount)` transfers `min(amount, balance, sweep_ceiling)` of the bound funding token to the immutable treasury address. Guards:

1. `status` must be terminal: `2` (settled), `3` (withdrawn), `4` (cancelled), or `5` (archived) — open/funded escrows are rejected.
2. `amount <= MAX_DUST_SWEEP_AMOUNT` (100,000,000 base units) — caps blast radius per call.
3. Legal hold blocks the sweep.
4. Treasury auth required.
5. **Liability floor:** the sweep is rejected if it would reduce the contract balance below outstanding investor liabilities.

### Decimals-aware sweep ceiling

A raw integer ceiling is either trivial or dangerously loose depending on the funding
token's decimals. The effective ceiling is therefore computed from the cached token
metadata (`DataKey::TokenMetadataCache`, written at `init` and refreshable via
`revalidate_token_cache`):

```text
policy_ceiling    = 10^decimals / 1000          (integer division; 0.1% of one whole token)
effective_ceiling = min(max(policy_ceiling, 1), MAX_DUST_SWEEP_AMOUNT)
```

- `DUST_SWEEP_POLICY_DIVISOR = 1_000`.
- `10^decimals` is computed with `i128::checked_pow`. If it overflows (`decimals >= 39`),
  the ceiling falls back to `MAX_DUST_SWEEP_AMOUNT`.
- Low decimals that yield `0` under integer division are clamped to `1` base unit so a
  positive sweep stays possible.
- When `TokenMetadataCache` is absent (legacy instances), the absolute backstop
  `MAX_DUST_SWEEP_AMOUNT` applies.
- The result is always in `1..=MAX_DUST_SWEEP_AMOUNT`; no overflow or bypass is possible.

Numeric examples:

| Asset | Decimals | `policy_ceiling` | Effective ceiling | Human-readable |
|---|---|---|---|---|
| Stellar USDC | 7 | 10,000 | 10,000 | 0.001 USDC |
| 6-decimal token | 6 | 1,000 | 1,000 | 0.001 token |
| 3-decimal token | 3 | 1 | 1 | 0.001 token |
| 0-decimal asset | 0 | 0 → clamp | 1 | 1 base unit |
| 12-decimal token | 12 | 1,000,000,000 | 100,000,000 (backstop) | 0.0001 token |
| 39+ decimals (overflow) | ≥ 39 | overflow → backstop | 100,000,000 (backstop) | backstop |

Rejection code remains [`EscrowError::SweepAmountExceedsMax`] (code 32).

### Liability floor invariant

The floor applies in terminal states 2–5. It uses `distributed_principal` to protect principal already owed to investors who have not yet received payment; archival does not disable this balance-safety check.

```
outstanding = funded_amount - distributed_principal
assert balance - sweep_amt >= outstanding   [statuses 2, 3, 4, and 5]
```

`DataKey::DistributedPrincipal` is a running total incremented atomically by investor claims, withdrawals, and refunds. This makes the invariant computable on-chain without iterating over all investor addresses.

- In a **settled** or **withdrawn** escrow, `funded_amount` reflects the total principal committed. If the integration has not yet disbursed principal off-chain, `distributed_principal` remains `0` and `outstanding == funded_amount`. The sweep is blocked until the balance genuinely exceeds liabilities.
- In a **cancelled** escrow, each `refund` call increments `distributed_principal`, reducing `outstanding`. Once all investors are refunded, `outstanding == 0` and any remaining balance is true dust.

All token transfers go through `external_calls::transfer_funding_token_with_balance_checks`, which:
- Records sender and recipient balances before the transfer.
- Calls `token.transfer`.
- Asserts sender decreased by exactly `amount` and recipient increased by exactly `amount`.

This catches fee-on-transfer tokens and malicious implementations at the host boundary (safe failure via panic).

`MAX_DUST_SWEEP_AMOUNT` is a compile-time absolute backstop. It is never exceeded, even
when a hostile or very small/large decimal value is cached.

## Consequences

- Only the configured SEP-41 funding token can be swept; other assets sent to the contract are untouched.
- Soroban does not allow classic EVM-style synchronous reentrancy, but the pre/post balance check still catches non-standard token economics.
- `DataKey::DistributedPrincipal` is an additive key (absent ⇒ `0`), backward-compatible per ADR-007.
- Integrations that custody principal on-chain must keep token balances reconciled with `funded_amount`. The liability floor now enforces this on-chain for the cancelled-state refund path.
- Operators should call `revalidate_token_cache()` if the token contract's decimals change; the sweep ceiling follows the cached value. Legacy instances without a cache keep the old backstop behaviour.
- For settled/withdrawn escrows where disbursement is off-chain, the floor does not apply and dust sweeps work as before.

## Rejected alternatives

- **Unrestricted sweep in any state:** would allow draining live principal as "dust."
- **No balance delta check:** would silently accept fee-on-transfer tokens and produce incorrect accounting.
- **Admin auth on sweep instead of treasury:** admin and treasury are separate roles by design; conflating them reduces separation of concerns.
- **Iterate all investor contributions to compute outstanding:** unbounded gas cost; the `DistributedPrincipal` counter achieves the same result in O(1).

## Test Coverage

Liability floor tests live in `escrow/src/tests/external_calls.rs`:

| Test name | What it checks | Expected result |
|-----------|---------------|-----------------|
| `sweep_liability_floor_allows_true_dust_after_all_refunded` | All refunded → outstanding = 0, dust swept | Passes |
| `sweep_liability_floor_blocks_sweep_when_investor_not_yet_refunded` | No refunds, balance = outstanding | Panics |
| `sweep_liability_floor_allows_sweep_of_excess_above_outstanding` | Partial refund, sweep only the surplus | Passes |
| `sweep_liability_floor_blocks_sweep_that_would_eat_into_outstanding` | Sweep exceeds surplus | Panics |
| `sweep_liability_floor_zero_funded_amount_allows_sweep` | Cancelled before any funding, stray tokens | Passes |
| `distributed_principal_accumulates_across_multiple_refunds` | Counter increments correctly per refund | Passes |

Decimals-aware ceiling tests live in `escrow/src/tests/dust_sweep_ceiling.rs`:

| Test name | What it checks | Expected result |
|---|---|---|
| `ceiling_typical_stellar_decimals` | 7 / 6 / 3 decimals map to 10,000 / 1,000 / 1 | Passes |
| `ceiling_low_decimals_clamp_to_one_unit` | 0–2 decimals clamp to 1 | Passes |
| `ceiling_high_and_hostile_decimals_clamp_to_backstop` | 12, 38, 39, 255, u32::MAX clamp to backstop | Passes |
| `ceiling_is_always_positive_and_bounded` | Result always in `1..=MAX_DUST_SWEEP_AMOUNT` | Passes |
| `sweep_accepts_exact_ceiling_and_rejects_ceiling_plus_one_for_7_decimals` | Boundary at ceiling and ceiling+1 | Passes / typed error 32 |
| `sweep_accepts_exact_ceiling_and_rejects_ceiling_plus_one_for_6_decimals` | Boundary at ceiling and ceiling+1 | Passes / typed error 32 |
| `sweep_zero_decimal_token_uses_minimum_one_unit_ceiling` | Hostile 0 decimals | Passes / typed error 32 |
| `sweep_huge_decimal_token_uses_absolute_backstop` | Hostile 50 decimals | Passes / typed error 32 |
| `sweep_without_cached_metadata_falls_back_to_backstop` | Legacy instance without cache | Passes |
| `revalidated_cache_updates_ceiling` | Cache refresh updates ceiling | Passes |

Balance-delta invariant tests live in `escrow/src/tests/external_calls_mocked.rs`:

| Test name | What it checks | Expected result |
|-----------|---------------|-----------------|
| `test_fee_on_transfer_token_rejected` | 1% fee token under-credits recipient | Panics |
| `test_balance_delta_conservation_with_standard_token` | Normal token, happy path | Passes |
| `test_zero_amount_rejected` | amount = 0 | Panics |
| `test_negative_amount_rejected` | amount = -50 | Panics |
| `test_insufficient_balance_rejected` | sender has 500, tries to send 1000 | Panics |
| `test_balance_delta_invariants_with_large_transfers` | Very large amount, no overflow | Passes |
| `test_balance_delta_invariants_with_multiple_recipients` | Two sequential transfers | Passes |

**Core invariant:** value is always conserved exactly, or the call panics. There is no partial-credit success path.

## Token Anomaly Breaker (Auto-Pause on Repeated Failures)

### Motivation

Custody contracts require operational resilience when a token misbehaves or when transient issues occur. If a token is broken (rebasing, fee-on-transfer, inconsistent balance arithmetic), repeatedly retrying transfers while awaiting operator intervention can lead to:

- Inconsistent ledger state (escrow's `funded_amount` vs. actual token balance diverges)
- Investor fund locks (money in contract but can't be recovered due to broken settlement path)
- Repeated panic-on-transfer cycles wasting operator time

### Design

An anomaly counter tracks transfer failures (codes 36–41) **per funding token** within a rolling ledger window:

**Thresholds and windows:**
- `TOKEN_ANOMALY_THRESHOLD = 3` anomalies
- `TOKEN_ANOMALY_WINDOW_LEDGERS = 3600` (~1 hour at 1 ledger/second)

**When a transfer fails with error codes 36–41:**
1. Increment the anomaly counter for that token (or reset if window expired)
2. If count reaches threshold, **immediately auto-pause the escrow** via `EscrowPaused` state
3. Emit `TokenAnomalyBreakerTripped` event with:
   - `token`: offending token address
   - `error_code`: the specific error (e.g., delta mismatch)
   - `anomaly_count`: how many anomalies in this window
   - `threshold`: configured threshold
   - `tripped_at_ledger`: ledger sequence when paused

**Post-breach:**
- **Mutations blocked:** `fund`, `settle`, `withdraw`, `claim`, `refund`, etc. all fail when paused
- **Reads allowed:** `get_escrow()`, `get_investor_contribution()`, event replay all work
- **Resume requires admin:** `set_escrow_paused(false)` unblocks mutations

### Operational Runbook

See [`docs/OPERATOR_RUNBOOK.md` § Anomaly Breaker Alert and Resume](#anomaly-breaker-alert-and-resume).

**High-level flow:**
1. `TokenAnomalyBreakerTripped` event emitted → operator alerting hook notifies on-call team
2. Operator verifies token contract (is it compromised? is network degraded?)
3. If token is excluded from allowlist:
   - Admin can safely resume and try alternative token
4. If token is legitimate but suffering transient issues:
   - Operator waits for root cause, then resumes after verification
5. If token is broken:
   - Governance votes to exclude it; new escrow created with trusted token

### Test Coverage (New)

| Test name | What it checks | Expected result |
|-----------|---------------|-----------------|
| `test_anomaly_breaker_no_pause_on_success` | Successful transfers don't trigger | No pause |
| `test_anomaly_breaker_auto_pause_at_threshold` | 3 errors within window → auto-pause | Paused |
| `test_anomaly_paused_escrow_blocks_mutations` | Paused escrow rejects fund/settle/etc. | Blocked mutations |
| `test_anomaly_paused_escrow_admin_resume` | Admin resumes after pause | Mutations allowed again |
| `test_anomaly_window_reset_after_expiry` | Window expires → counter resets | Count reset |
| `test_anomaly_breaker_event_emission` | Event emitted exactly once per breach | Event verified |

### Constants

```rust
/// When this many transfer anomalies occur within the window, auto-pause.
pub const TOKEN_ANOMALY_THRESHOLD: u32 = 3;

/// Rolling window in ledgers; anomalies older than this don't count.
pub const TOKEN_ANOMALY_WINDOW_LEDGERS: u32 = 3600;  // ~1 hour
```

### Storage

```rust
// New DataKey variant (additive):
DataKey::TokenAnomalyBreakerTripped

// New struct:
pub struct TokenAnomalyCounter {
    pub count: u32,
    pub window_start_ledger: u32,
    pub last_error_code: u32,
}
```

All anomaly tracking is **additive** (new keys, no layout changes to existing types), so it is backward-compatible per ADR-007.
