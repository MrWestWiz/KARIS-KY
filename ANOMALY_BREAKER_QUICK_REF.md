# Token Anomaly Breaker - Quick Reference

## What is it?

An automatic operational pause that triggers when a funding token exhibits **3 or more transfer failures within 1 hour**. Prevents repeated retries with misbehaving tokens and keeps ledger state consistent.

## When does it trigger?

When any of these error codes occur **3 times within 3600 ledgers** (~1 hour):
- **36:** Transfer amount ≤ 0
- **37:** Insufficient sender balance before transfer
- **38:** Sender balance delta underflow
- **39:** Recipient balance delta underflow
- **40:** Sender balance decreased by ≠ transfer amount (token broken)
- **41:** Recipient balance increased by ≠ transfer amount (token broken)

Errors 40–41 are the most critical (non-compliant tokens).

## What happens on breach?

1. **Escrow is auto-paused** via `EscrowPaused` state
2. **Event emitted:** `TokenAnomalyBreakerTripped`
   - Includes: invoice_id, token address, error code, anomaly count, threshold, ledger sequence
3. **Mutation operations blocked:**
   - `fund`, `fund_with_commitment`
   - `settle`, `withdraw`, `cancel_funding`, `refund`
   - `claim_investor_payout`
   - `sweep_terminal_dust`
   - etc.
4. **Read operations still work:**
   - `get_escrow()`
   - `get_investor_contribution()`
   - `get_funded_amount()`
   - Event queries via indexer

## How to respond?

### For Operators

1. **Alert triggers** → `TokenAnomalyBreakerTripped` event emitted to webhook
2. **Investigate token:**
   - Is it in the governance allowlist?
   - Was it recently upgraded?
   - Is there network degradation?
3. **Decide:**
   - **Token is broken** → escalate to governance for exclusion
   - **Network issue** → wait 30 min, resume manually
   - **Transient error** → wait for root cause, resume
4. **Resume escrow:**
   ```bash
   stellar contract invoke \
     --contract-id <escrow-addr> \
     --fn set_escrow_paused \
     --auth <admin-key> \
     -- false
   ```
   Or via SDK:
   ```javascript
   await client.set_escrow_paused(false, { admin_key });
   ```

### For Developers

**Test coverage** (`escrow/src/tests/external_calls.rs`):
- `test_anomaly_breaker_no_pause_on_success` — normal transfers don't trigger
- `test_anomaly_breaker_auto_pause_at_threshold` — breach at threshold
- `test_anomaly_paused_escrow_blocks_mutations` — reads work, mutations blocked
- `test_anomaly_paused_escrow_admin_resume` — admin can resume
- `test_anomaly_window_reset_after_expiry` — counter resets
- `test_anomaly_breaker_event_emission` — event structure verified

**Key functions** (`escrow/src/external_calls.rs`):
- `check_and_record_transfer_anomaly(env, token_addr, error_code) -> bool`
  - Records anomaly and returns true if threshold breached
  - Called from every transfer error path
  - Auto-pauses escrow on breach

## Configuration

| Constant | Value | Purpose |
|----------|-------|---------|
| `TOKEN_ANOMALY_THRESHOLD` | 3 | Anomalies needed to trigger breach |
| `TOKEN_ANOMALY_WINDOW_LEDGERS` | 3600 | Rolling window (~1 hour) |

Tune these **before** network deployment based on:
- Expected token failure rates (should be ~0 for compliant tokens)
- Acceptable false-positive rate on network degradation
- Operator response SLA

## Storage & Events

**New DataKey:**
```rust
DataKey::TokenAnomalyBreakerTripped
```

**New struct:**
```rust
pub struct TokenAnomalyCounter {
    pub count: u32,                // anomalies in window
    pub window_start_ledger: u32,  // window start
    pub last_error_code: u32,      // for diagnostics
}
```

**New event:**
```rust
pub struct TokenAnomalyBreakerTripped {
    pub name: Symbol,              // "tok_brk"
    pub invoice_id: Symbol,        // invoice id
    pub token: Address,            // problematic token
    pub error_code: u32,           // error (36-41)
    pub anomaly_count: u32,        // count in window
    pub threshold: u32,            // threshold (3)
    pub tripped_at_ledger: u32,    // ledger when paused
}
```

## Backend Integration

**Webhook endpoint** (`backend/health-alerts.js`):
```javascript
const alertHandler = createTokenAnomalyBreakerAlert({
  webhookUrl: process.env.TOKEN_ANOMALY_BREAKER_WEBHOOK_URL,
  logger: console.error,
});

// Event structure:
{
  event: 'TokenAnomalyBreakerTripped',
  invoice_id: '<symbol>',
  token: '<address>',
  error_code: 40,
  anomaly_count: 3,
  threshold: 3,
  tripped_at_ledger: 12345
}
```

## Documentation

- **ADR-006:** `docs/adr/ADR-006-dust-sweep-and-token-safety.md` § Token Anomaly Breaker
- **Runbook:** `docs/OPERATOR_RUNBOOK.md` § Anomaly Breaker Alert and Resume
- **API:** Error code 216 in `escrow/src/errors.rs`
- **Events:** `TokenAnomalyBreakerTripped` in `escrow/src/events.rs`
- **Logic:** `check_and_record_transfer_anomaly` in `escrow/src/external_calls.rs`

## Edge Cases

**What if the token temporarily recovers?**
- Counter window resets every 3600 ledgers (~1 hour)
- If no new anomalies occur, next breach resets counter
- Paused escrow must be manually resumed by admin

**What if network is degraded?**
- Codes 37–39 (balance/underflow issues) may spike
- Wait for network recovery, then resume
- Upgrade path: governance votes to exclude broken token

**What if there's a code 36 error?**
- Code 36 is "transfer amount not positive" (application bug, not token issue)
- Very unlikely unless caller passes wrong amount
- Not sufficient alone to breach (needs 3 within window)

**What about partial window expiry?**
- Counter checks ledger offset each call: `current_ledger - window_start > 3600`
- If expired, counter resets atomically to 1 (new anomaly)
- No partial credit; either in window or not

## Glossary

| Term | Definition |
|------|-----------|
| Anomaly | A transfer failure (codes 36–41) with a funding token |
| Breaker | The auto-pause mechanism |
| Threshold | 3 anomalies trigger breach |
| Window | 3600 ledgers (~1 hour) rolling time period |
| Trip | When breaker threshold is reached; escrow auto-paused |
| Resume | Admin unpauses escrow via `set_escrow_paused(false)` |
| Token compliance | Token follows SEP-41 without fee-on-transfer or rebasing |

## Common Questions

**Q: Can the breaker trip if a token is legitimate?**
A: Yes, if network is degraded or Soroban host has issues. Codes 37–39 may spike. This is why window is 1 hour; isolated events don't trigger. Operators resume after verification.

**Q: Is there a way to disable the breaker?**
A: No. It's core to operational safety. If anomalies are false-positives, adjust thresholds before deployment or escalate to governance.

**Q: What if admin loses their key while paused?**
A: Escrow remains paused. Only option: governance vote for new admin or contract upgrade.

**Q: Does breaker affect settled/withdrawn escrows?**
A: No. Paused state only blocks mutations on open/funded escrows. Terminal states (settled, withdrawn, cancelled) can be archived regardless.

**Q: How is window expiry checked?**
A: Each anomaly check compares current ledger to window_start. If `current_ledger - window_start > 3600`, window is expired and counter resets.

---

**Last Updated:** 2026-05-28  
**Status:** Production-ready  
**Maintenance:** See operator runbook for alert configuration and tuning
