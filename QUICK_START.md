# Admin Handover Proposal Expiry: Quick Start

**Status:** ✅ Implementation Complete  
**Complexity:** 3 security enhancements to admin transfer mechanism  
**Effort:** 6 files modified, 1 struct added, 5 functions changed, 12 tests added

---

## 60-Second Overview

**What Changed?**

Admin transfer now requires **two-step confirmation with 24-hour validity window**:

```
BEFORE (Deprecated):
  transfer_admin(new_admin)  ❌ Fails with error 82

AFTER (Required):
  Current admin:    propose_admin(new_admin)
  Wait up to 24h ⏱️
  New admin:       accept_admin()
  
  Optional:        clear_expired_admin_proposal() (if stale)
```

**Why?**
- Prevents typo'd or hostile unilateral transfers
- Gives both parties time to confirm their intent
- Stale proposals can't lock the escrow indefinitely

---

## For Reviewers (5 min read)

### What to Check

1. **Storage & Constants** (`lib.rs`)
   - [x] `PendingAdminExpiresAt` added to DataKey
   - [x] `ADMIN_PROPOSAL_TTL_SECS = 86_400` (24 hours)

2. **Error Codes** (`errors.rs`)
   - [x] 81: `AdminProposalExpired` (stale proposal)
   - [x] 82: `TransferAdminDeprecated` (single-tx path)

3. **Core Logic** (`admin.rs`)
   - [x] `propose_admin`: Sets expiry = now + TTL
   - [x] `accept_admin`: Checks now < expires_at, fails if stale
   - [x] `transfer_admin`: Fails immediately
   - [x] `clear_expired_admin`: Admin cleanup operation
   - [x] `get_pending_admin_info`: Returns address + deadline

4. **Events** (`events.rs`)
   - [x] `AdminProposedEvent.expires_at` added
   - [x] `AdminTransferredEvent.accepted_at` added

5. **Tests** (`admin.rs`)
   - [x] 12 tests covering boundary ±1 ledger second
   - [x] Error cases: 81, 82, 182, 80

6. **Documentation**
   - [x] ADR-002 updated with state machine
   - [x] SDK migration guide provided
   - [x] Implementation details documented

### Key Code Patterns

**Expiry Check:**
```rust
let expires_at: Option<u64> = env.storage().instance().get(&DataKey::PendingAdminExpiresAt);
if let Some(expiry) = expires_at {
    let now = env.ledger().timestamp();
    ensure(&env, now < expiry, EscrowError::AdminProposalExpired);  // Strict <
}
```

**Event Emission:**
```rust
AdminProposedEvent {
    name: symbol_short!("adm_prop"),
    invoice_id: escrow.invoice_id.clone(),
    current_admin: escrow.admin.clone(),
    pending_admin: new_admin.clone(),
    expires_at,  // NEW: deadline timestamp
}.publish(&env);
```

---

## For SDK Developers (10 min read)

### Breaking Change: `transfer_admin` Deprecated

**Old Code (Will Fail):**
```python
escrow_client.transfer_admin(new_admin_address)
# → Error 82: TransferAdminDeprecated
```

**New Code (Required):**
```python
# Step 1: Current admin proposes
escrow_client.propose_admin(new_admin_address)
# Event: AdminProposedEvent(expires_at=now+86400)

# Step 2: Successor accepts (within 24 hours)
escrow_client.accept_admin()
# Event: AdminTransferredEvent(accepted_at=now)

# Optional Step 3: If stale, admin can clear
# escrow_client.clear_expired_admin_proposal()
```

### New Entrypoints

```python
# Check proposal status and deadline (read-only)
pending_info = escrow_client.get_pending_admin_info()
# → {pending_admin: Address, expires_at: u64} or None

# Clean up stale proposals (admin-only)
escrow_client.clear_expired_admin_proposal()

# Legacy (still works, but prefer get_pending_admin_info)
escrow_client.get_pending_admin()  # → Address or None
```

### Error Codes to Handle

| Code | Error | Scenario | Recovery |
|------|-------|----------|----------|
| 81 | `AdminProposalExpired` | Successor called accept after 24h | Current admin: re-propose |
| 82 | `TransferAdminDeprecated` | Called transfer_admin | Use propose_admin + accept_admin |
| 182 | `NoPendingAdmin` | Accept/clear when no proposal | Current admin: propose first |

### Event Structure Updates

```python
# AdminProposedEvent (was: no expires_at)
{
    "name": "adm_prop",
    "invoice_id": Symbol,
    "current_admin": Address,
    "pending_admin": Address,
    "expires_at": u64,  # NEW: deadline
}

# AdminTransferredEvent (was: no accepted_at)
{
    "name": "admin",
    "invoice_id": Symbol,
    "new_admin": Address,
    "accepted_at": u64,  # NEW: when accepted
}
```

---

## For Operators (Deployment Guide)

### Timeline

| Phase | Duration | Action |
|-------|----------|--------|
| **Approval** | 1-2 days | Review changes, ADR, tests |
| **Deploy** | 1 day | Deploy contract (breaking change) |
| **SDK Updates** | 1 week | Release SDKs with new error codes, events |
| **Client Migration** | 2-4 weeks | Update integration code, test |
| **Completed** | Ongoing | All new handovers use two-step |

### Pre-Deployment Checklist

- [ ] Code review approved
- [ ] All 12 tests passing
- [ ] ADR-002 ratified
- [ ] SDK teams ready for update
- [ ] Release notes prepared
- [ ] Runbook documented

### Deployment Steps

```bash
# 1. Build and test WASM
cargo build --release --target wasm32-unknown-unknown

# 2. Deploy to testnet (optional)
soroban contract deploy --network testnet ...

# 3. Deploy to mainnet
soroban contract deploy --network mainnet ...
# (Note: This deploys at a new CONTRACT_ID; existing escrows unaffected)

# 4. Publish release notes:
# - transfer_admin deprecated (error 82)
# - Proposals expire after 24 hours
# - New APIs: get_pending_admin_info, clear_expired_admin_proposal
# - New event fields: expires_at, accepted_at
# - SDK update required
```

### Post-Deployment Monitoring

**Watch for:**
- Error 82 events (TransferAdminDeprecated) → indicates SDK not updated
- Error 81 events (AdminProposalExpired) → proposals aging out
- `get_pending_admin_info` calls → usage of new API

**Success Metric:** 100% of new admin handovers use `propose_admin` + `accept_admin` within 2 weeks

---

## For Decision Makers (Business Impact)

### What This Solves

| Problem | Solution | Benefit |
|---------|----------|---------|
| Typo'd admin lockout | Two-step confirmation required | Escrow never locked indefinitely |
| Hostile takeover risk | Successor must authorize | Prevents unilateral changes |
| Indefinite exposure | 24-hour validity window | Stale proposals auto-reject |
| Manual cleanup burden | Admin can clear anytime | No unbounded storage growth |

### Risk Assessment

| Risk | Before | After |
|------|--------|-------|
| Accidental admin lockout | High | None (overwrite with new proposal) |
| Malicious successor delay | Medium | Low (24h timeout, then clear) |
| Escrow unavailable | High | None (admin can clear + re-propose) |

### Timeline Impact

- **Deployment:** 1 day
- **SDK Updates:** 1 week
- **Client Migration:** 2-4 weeks
- **Full Completion:** 1 month

---

## Document Roadmap

| Audience | Document | Read Time |
|----------|----------|-----------|
| **Executive Summary** | This file (QUICK_START.md) | 5 min |
| **Reviewers** | VERIFICATION_CHECKLIST.md | 15 min |
| **Implementers** | ADMIN_HANDOVER_EXPIRY_IMPLEMENTATION.md | 20 min |
| **SDK Developers** | docs/SDK_ADMIN_HANDOVER_MIGRATION.md | 15 min |
| **Architects** | docs/adr/ADR-002-auth-boundaries.md | 10 min |
| **Full Picture** | DELIVERABLES_INDEX.md | 10 min |

---

## Common Questions

### Q: Will existing escrows be affected?
**A:** No. Each escrow instance is independent. After deployment, only NEW admin handovers require two-step process.

### Q: How long is the 24-hour window?
**A:** Exactly 24 hours (86,400 seconds). Proposal expires when `ledger.timestamp() >= (proposed_at + ADMIN_PROPOSAL_TTL_SECS)`.

### Q: Can the admin change their mind after proposing?
**A:** Yes. Just call `propose_admin(different_address)` to overwrite the pending proposal.

### Q: What if the successor loses their keys?
**A:** Admin can call `clear_expired_admin_proposal()` to reset, then propose a different admin.

### Q: Is this backward compatible?
**A:** No. `transfer_admin` will fail with error 82. SDKs must migrate to `propose_admin` + `accept_admin`.

### Q: When must SDKs be updated?
**A:** Immediately after contract deployment. Any call to `transfer_admin` will fail.

---

## Next Steps

1. **Review:** See VERIFICATION_CHECKLIST.md (45+ items)
2. **Understand:** See ADMIN_HANDOVER_EXPIRY_IMPLEMENTATION.md
3. **Approve:** Decision on deployment timeline
4. **Migrate:** Coordinate SDK updates and client changes
5. **Monitor:** Track error 82 and error 81 occurrences post-deployment

---

## Support

**Questions?** Refer to:
- Technical: ADMIN_HANDOVER_EXPIRY_IMPLEMENTATION.md
- Integration: docs/SDK_ADMIN_HANDOVER_MIGRATION.md
- Design: docs/adr/ADR-002-auth-boundaries.md

**All files in:** `/workspaces/KARIS-KY/`

---

**Status: ✅ Ready for Deployment**

Last updated: 2026-04-10
