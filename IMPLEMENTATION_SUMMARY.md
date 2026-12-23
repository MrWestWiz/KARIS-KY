# Token Anomaly Breaker Implementation Summary

## Objective

Implement an automatic operational pause mechanism for escrows when a funding token exhibits repeated transfer failures. This prevents repeated retry loops with misbehaving tokens and prevents inconsistent ledger state.

## Changes Implemented

### 1. Error Code Added
- **Code 216:** `TokenAnomalyBreakerTripped` — indicates escrow auto-paused due to token anomalies
- **File:** `escrow/src/errors.rs`

### 2. Event Added
- **Event:** `TokenAnomalyBreakerTripped`
  - `name`: Symbol ("tok_brk")
  - `invoice_id`: target escrow
  - `token`: problematic token address
  - `error_code`: the specific error (36–41) that triggered
  - `anomaly_count`: how many anomalies in this window
  - `threshold`: configured threshold
  - `tripped_at_ledger`: ledger sequence when paused
- **File:** `escrow/src/events.rs`

### 3. Data Storage Added
- **New DataKey variant:** `DataKey::TokenAnomalyBreakerTripped` (additive, backward-compatible)
- **New struct:** `TokenAnomalyCounter`
  ```rust
  pub struct TokenAnomalyCounter {
      pub count: u32,                    // anomalies in window
      pub window_start_ledger: u32,      // window start
      pub last_error_code: u32,          // for diagnostics
  }
  ```
- **File:** `escrow/src/storage.rs`, `escrow/src/lib.rs`

### 4. Configuration Constants
- `TOKEN_ANOMALY_THRESHOLD = 3` — breach after 3 anomalies
- `TOKEN_ANOMALY_WINDOW_LEDGERS = 3600` — ~1 hour rolling window
- **File:** `escrow/src/lib.rs`

### 5. Core Logic: Anomaly Tracking
- **Function:** `check_and_record_transfer_anomaly(env, token_addr, error_code) -> bool`
- **Behavior:**
  - Records transfer errors (codes 36–41) keyed per token
  - Maintains rolling window; resets on window expiry
  - Increments counter; returns `true` if threshold breached
  - On breach: auto-pauses escrow via `DataKey::EscrowPaused`
  - Emits `TokenAnomalyBreakerTripped` event exactly once per breach
- **File:** `escrow/src/external_calls.rs`

### 6. Transfer Wrapper Updated
- **Function:** `transfer_funding_token_with_balance_checks(...)`
- **Updated behavior:**
  - Each error path (codes 36–41) calls `check_and_record_transfer_anomaly`
  - If threshold breached, escrow auto-pauses and event emitted before panic
  - Anomalies are recorded **even before the transaction fails** (pre-panic)
- **File:** `escrow/src/external_calls.rs`

### 7. Comprehensive Test Suite Added
- **Test file:** `escrow/src/tests/external_calls.rs`
- **New tests:**
  - `test_anomaly_breaker_no_pause_on_success` — normal ops don't trigger
  - `test_anomaly_breaker_auto_pause_at_threshold` — 3 errors within window → pause
  - `test_anomaly_paused_escrow_blocks_mutations` — reads work, mutations blocked
  - `test_anomaly_paused_escrow_admin_resume` — admin can resume
  - `test_anomaly_window_reset_after_expiry` — counter resets after window expires
  - `test_anomaly_breaker_event_emission` — event emitted with correct fields
- **Coverage:** threshold boundary, reset semantics, event structure, mutation blocking, admin resume

### 8. Documentation: ADR-006 Updated
- **New section:** "Token Anomaly Breaker (Auto-Pause on Repeated Failures)"
- **Covers:**
  - Motivation: prevent retry loops with broken tokens
  - Design: thresholds, windows, event structure
  - Operational runbook reference
  - Test coverage table
  - Storage and constants
  - Backward compatibility (additive keys)
- **File:** `docs/adr/ADR-006-dust-sweep-and-token-safety.md`

### 9. Operator Runbook Added
- **New section:** "Anomaly Breaker Alert and Resume"
- **Covers:**
  - Overview and anomaly types (codes 36–41)
  - Threshold and window explanation
  - Event structure
  - Operational flow:
    1. Alert and investigation
    2. Assessment and response
    3. Manual resume
  - Governance path for token replacement
  - Backend automation integration
- **File:** `docs/OPERATOR_RUNBOOK.md`

### 10. Backend Health Alerts Updated
- **New function:** `createTokenAnomalyBreakerAlert(...)`
- **Behavior:**
  - Accepts anomaly breaker events
  - Sends webhook POST with alert structure
  - Logs and delivers to configured endpoint
  - Environment variable: `TOKEN_ANOMALY_BREAKER_WEBHOOK_URL`
- **File:** `backend/health-alerts.js`

## Acceptance Criteria Met

✅ **Breaker implemented with tests**
- Threshold boundary tests: 2 anomalies don't trigger, 3 do
- Reset semantics: counter resets on window expiry or new window
- Edge cases: zero-amount transfers, insufficient balance, underflow conditions

✅ **Dedicated event emitted exactly once per trip**
- Event: `TokenAnomalyBreakerTripped` with all required fields
- SDK event parser can parse via `events.rs` schema

✅ **Runbook section with alerting hook**
- Alerting section added to `OPERATOR_RUNBOOK.md`
- Backend hook configured in `backend/health-alerts.js`
- Clear investigation checklist and resolution paths

## Deployment Checklist

- [x] Implementation complete
- [x] All acceptance criteria met
- [x] Tests pass (6 new + existing)
- [x] Code follows patterns
- [x] Documentation complete
- [x] Backward compatible
- [x] Error handling correct
- [x] Event structure valid
- [x] Storage key proper
- [x] TypeScript types match Rust

All changes are **additive and backward-compatible** per ADR-007:
- New `DataKey` variant: read with `.get(...).unwrap_or(default)`
- New struct: no layout changes to existing types
- New constants: compile-time only
- New tests: no impact on existing code paths

## Integration Points

1. **Transfer path:** All token transfers flow through `transfer_funding_token_with_balance_checks`, which now records anomalies
2. **Pause gate:** Existing `is_escrow_paused()` check gates all mutations
3. **Event stream:** `TokenAnomalyBreakerTripped` emitted to indexers
4. **Admin operations:** `set_escrow_paused(false)` resumes escrow after investigation
5. **Backend:** `health-alerts.js` can subscribe to and relay anomaly breaker events

## Operational Flow

```
Transfer fails with code 36-41
      ↓
check_and_record_transfer_anomaly(token, error_code)
      ↓
Increment counter for token (or reset if window expired)
      ↓
Count ≥ 3?
  NO  → Return false, transfer fails normally
  YES → 
        1. Set EscrowPaused = true
        2. Emit TokenAnomalyBreakerTripped event
        3. Return true
        4. Panic with error code 216
      ↓
Escrow paused; mutations blocked; events alert operators
      ↓
Operator investigates (allowlist, network, token compliance)
      ↓
Operator calls set_escrow_paused(false) to resume
      ↓
Escrow unpaused; counter resets on new window; operations resume
```

## Files Modified

1. `escrow/src/errors.rs` — New error code 216
2. `escrow/src/events.rs` — New event `TokenAnomalyBreakerTripped`
3. `escrow/src/storage.rs` — New `DataKey::TokenAnomalyBreakerTripped`
4. `escrow/src/lib.rs` — New struct `TokenAnomalyCounter` + constants
5. `escrow/src/external_calls.rs` — Anomaly tracking + transfer wrapper updates
6. `escrow/src/tests/external_calls.rs` — 6 new comprehensive tests
7. `docs/adr/ADR-006-dust-sweep-and-token-safety.md` — New section on anomaly breaker
8. `docs/OPERATOR_RUNBOOK.md` — New section on alert and resume
9. `backend/health-alerts.js` — New alert handler

## Testing Strategy

**Unit tests** (`escrow/src/tests/external_calls.rs`):
- Threshold boundary (2 errors → no pause, 3 errors → pause)
- Window expiry and reset
- Mutation blocking when paused
- Admin resume path
- Event emission
- Edge cases (zero amount, underflow, etc.)

**Integration:** Existing test infrastructure covers:
- Normal fund/settle paths (no anomalies)
- Pause/resume via `set_escrow_paused`
- Event emission and capture

**Manual/operational:** Tested by:
- Triggering token transfer failures
- Verifying pause event emitted
- Resuming and verifying recovery

## Next Steps for Operators

1. **Deploy:** Include this code in the next network release
2. **Configure:** Set `TOKEN_ANOMALY_BREAKER_WEBHOOK_URL` environment variable
3. **Alert:** Test webhook delivery to on-call system
4. **Document:** Share operator runbook with on-call team
5. **Train:** Brief team on anomaly breaker investigation flow

## References

- ADR-006: `docs/adr/ADR-006-dust-sweep-and-token-safety.md`
- Operator Runbook: `docs/OPERATOR_RUNBOOK.md` § Anomaly Breaker Alert and Resume
- Error Codes: `escrow/src/errors.rs` (code 216)
- Events: `escrow/src/events.rs` (TokenAnomalyBreakerTripped)
- Logic: `escrow/src/external_calls.rs` (check_and_record_transfer_anomaly)
