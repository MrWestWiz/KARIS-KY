# Escrow Numeric Model

This contract uses Soroban host values and Rust integer types directly. It does not emulate EVM integer wrapping, fixed-point decimals, or token-specific decimal rules.

## Amounts: `i128`

- Funding amounts, targets, contributions, dust-sweep amounts, and collateral metadata amounts are stored as signed `i128` values.
- State-changing entrypoints that accept funding-like amounts require strictly positive values before storage updates.
- Token amounts must be passed in the token's smallest unit. The escrow contract does not read token decimals to rescale user-facing amounts.
- `funded_amount` is accumulated with `checked_add`. If `funded_amount + amount` exceeds `i128::MAX`, the contract panics with `funded_amount overflow` and the Soroban invocation aborts.
- Per-investor `InvestorContribution(Address)` is accumulated with `checked_add`. If `prev_contribution + amount` exceeds `i128::MAX`, the contract panics with `investor contribution overflow` and the Soroban invocation aborts.
- The contract does not saturate, clamp, or intentionally wrap funding totals.

## Commitment locks: `u64`

- Ledger timestamps and lock durations use `u64` seconds from `Env::ledger().timestamp()`.
- `fund_with_commitment` stores `InvestorClaimNotBefore` as `now + committed_lock_secs` when the commitment is non-zero.
- That addition uses `checked_add`. If the result would exceed `u64::MAX`, the contract panics with `investor claim time overflow` and the Soroban invocation aborts.
- A zero commitment stores `0`, meaning no additional investor claim-time gate.
- Boundary values are inclusive: a timestamp plus commitment that equals `u64::MAX` is representable; only values above `u64::MAX` fail.

## Custody assertions and tolerance policy

This contract asserts custody sufficiency at all value-bearing transitions: **settle**, **claim**, **batch_claim**, **delegate_claim**, **reinvest**, and **refund**. These assertions verify that the contract's token balance covers recorded liabilities (principal and accrued yield).

### Liabilities and custody formula

For each value transition, the contract computes:

```text
base_liability = funded_amount - distributed_principal
  (outstanding principal owed to investors after refunds)

gross_coupon = settlement_basis * yield_bps / 10_000
  (yield accrued on the settled amount)

fee_amount = gross_coupon * fee_bps / 10_000
  (protocol fee collected)

net_coupon = gross_coupon - fee_amount
  (net yield available to investors after fee deduction)

total_liability = base_liability + net_coupon
  (principal + net yield)

tolerance = (total_liability * CUSTODY_ASSERTION_DUST_TOLERANCE_BIPS) / 10_000
  (acceptable discrepancy, default 10 bps = 0.1%)

Assertion passes if: contract_balance >= total_liability - tolerance
```

### Tolerance rationale

A small tolerance (10 bps = 0.1%) is acceptable because:

- **Dust from prior sweeps**: `sweep_terminal_dust` rounds down when computing effective amounts, leaving small remainders in the contract.
- **Rounding artifacts**: All yield calculations use basis-point arithmetic; fixed-point division can produce small precision loss.
- **Fixed-point conversion**: Transitions between principal, yield, and fees involve multiple divisions; compounding rounding differences are bounded.

### Violations and error handling

If `contract_balance < total_liability - tolerance`, the contract emits `EscrowError::InsufficientContractBalance` (code 183) and **halts**:

- **Settle**: Settlement is blocked.
- **Claim / Batch Claim / Delegate Claim**: Individual or batch claims are blocked.
- **Reinvest**: Reinvestment is blocked.
- **Refund**: Refund is blocked.

This prevents inconsistent book-keeping: the contract will never record a claim, refund, or settlement while unable to service remaining investor liabilities.

### Custody constants

```rust
/// Custody assertion tolerance in basis points (0.1% = 10 bps).
pub const CUSTODY_ASSERTION_DUST_TOLERANCE_BIPS: i64 = 10;
```

See [`escrow/src/constants.rs`](../escrow/src/constants.rs).

## Funding invariants (property-based)

This contract's funding accounting and state transitions are intended to obey these invariants for all orderings of `fund` / `fund_with_commitment` calls.

- **Conservation (principal accounting):** while the escrow is open, `escrow.funded_amount` must equal the sum of every investor's stored `get_contribution(addr)`.
- **Unique funder count:** `get_unique_funder_count()` must equal the number of distinct investor addresses whose `get_contribution(addr) > 0`.
- **Cap enforcement (never exceeded):**
  - When `max_per_investor` is configured, each investor's running contribution must never exceed the configured cap.
  - When `max_unique_investors` is configured, the contract must never allow more distinct funders than the configured cap.
- **Status transition:** `escrow.status` must flip from `0` (open) to `1` (funded) **exactly at the first call** where `funded_amount >= funding_target` becomes true.
- **FundingCloseSnapshot semantics:** on the funded transition, `FundingCloseSnapshot` is written once with `total_principal == escrow.funded_amount` (including over-funding), and it must remain immutable across later reads.

These invariants are validated with randomized property tests in `escrow/src/tests/properties.rs`.

## Executable numeric examples

These asserted rustdoc examples call the same helpers used by the contract:

- [Payout computation](../escrow/src/numeric_examples/payout.md#payout-computation)
- [Fee application](../escrow/src/numeric_examples/fee.md#fee-application)
- [Tier selection](../escrow/src/numeric_examples/tier.md#tier-selection)
- [Yield slippage](../escrow/src/numeric_examples/slippage.md#yield-slippage)

## Integration Guidance

- Off-chain callers should validate amount and lock-duration inputs before submitting transactions, especially when simulating near integer limits.
- Risk and accounting systems should use integer arithmetic for base-unit amounts and rational math for pro-rata ratios; avoid floating-point rounding when reconciling on-chain state.
- Maturity and claim-lock checks are ledger-time checks, not wall-clock oracle checks.
- Unsupported token economics remain out of scope. Fee-on-transfer, rebasing, malicious, or callback-heavy tokens are covered separately in [`escrow/src/external_calls.rs`](../escrow/src/external_calls.rs) and [`ESCROW_TOKEN_INTEGRATION_CHECKLIST.md`](ESCROW_TOKEN_INTEGRATION_CHECKLIST.md).


---

## Yield slippage: measurement basis and event-emission multiplicity

### Triple definition

`get_investor_yield_slippage(investor)` returns a triple `(expected_yield_bps, actual_yield_bps, deviation_bps)`:

| Field | Source | Type |
|---|---|---|
| `expected_yield_bps` | `InvoiceEscrow::yield_bps` (escrow-level base, set at `init`) | `i64` |
| `actual_yield_bps` | `DataKey::InvestorEffectiveYield(investor)` if set, else `yield_bps` | `i64` |
| `deviation_bps` | `abs(actual_yield_bps - expected_yield_bps)` | `i64` |

`DataKey::InvestorEffectiveYield` is set **at the investor's first deposit** via `fund` or `fund_with_commitment`. It records the tier-adjusted yield the investor locked in at that moment. Investors who fund without a yield-tier commitment receive the escrow base yield; their effective yield equals `expected_yield_bps` and `deviation_bps == 0`.

### Measurement window

The measurement is anchored at **funding close** (`status` transitions from `0` to `1`): the effective yield is set once at the first deposit and is immutable thereafter. The comparison always uses the escrow base yield from `InvoiceEscrow::yield_bps`, not any yield stored at settlement time. The deviation therefore reflects the spread from the escrow's originally advertised rate, computed at the moment of investor entry.

### Worked numeric example

```
Escrow base yield:          yield_bps = 800   (8.00 %)
Investor effective yield:   actual    = 1200  (12.00 %, locked via tier at deposit)
Deviation:                  abs(1200 - 800) = 400 bps
Configured threshold:       yield_slippage_threshold = 300 bps

Result: 400 > 300 --> YieldSlippageWarning emitted at claim time
```

No-slippage example:

```
Escrow base yield:          yield_bps = 800
Investor effective yield:   actual    = 800   (no tier, falls back to base)
Deviation:                  abs(800 - 800) = 0 bps
Configured threshold:       yield_slippage_threshold = 150 bps

Result: 0 <= 150 --> no event emitted
```

Exact boundary: when `deviation_bps == threshold_bps` (equal) no warning is emitted. The check is strictly greater-than: `deviation_bps > threshold_bps`.

### Event emission multiplicity

`detect_yield_slippage` is called once per successful `claim_investor_payout` execution. Because `claim_investor_payout` is **idempotent** (a second call for an already-claimed investor exits before reaching the slippage check via the `DataKey::InvestorClaimed` guard), `YieldSlippageWarning` is emitted **at most once per investor per escrow**. No separate deduplication key is needed.

Corollaries:

- A **blocked claim** (e.g. commitment lock not yet expired, legal hold, wrong status) returns an error before reaching `detect_yield_slippage` and emits no slippage event.
- A **second call after a successful claim** is silently skipped by the idempotency guard and also emits no event.
- Neither path can produce a duplicate `YieldSlippageWarning` for the same investor.

### Storage fields involved

| Key | Location | Purpose |
|---|---|---|
| `DataKey::YieldSlippageThreshold` | Instance storage | Configured threshold in bps (`0` = disabled) |
| `DataKey::InvestorEffectiveYield(Address)` | Persistent storage | Per-investor effective yield set at first deposit |
| `InvoiceEscrow::yield_bps` | Instance storage (escrow struct) | Escrow base yield (`expected_yield_bps`) |
| `DataKey::InvestorClaimed(Address)` | Persistent storage | Idempotency guard preventing duplicate events |

### Verification

The triple can be verified by reading the raw storage values directly:

```rust
// expected
let expected = escrow.yield_bps;

// actual (falls back to expected when no entry)
let actual = env.storage().persistent()
    .get::<_, i64>(&DataKey::InvestorEffectiveYield(investor.clone()))
    .unwrap_or(expected);

// deviation
let deviation = (actual - expected).abs();

// cross-check with the getter
assert_eq!(
    client.get_investor_yield_slippage(&investor),
    (expected, actual, deviation)
);
```

This recomputation is exercised in `escrow/src/tests/yield_slippage.rs`.
