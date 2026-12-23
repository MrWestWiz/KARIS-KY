# SDK Migration Guide: Admin Handover Expiry

**Status:** Complete  
**Breaking Change Level:** Major (error on `transfer_admin`)

---

## Summary

The admin handover mechanism now enforces a **24-hour proposal validity window** and **eliminates the single-transaction bypass**. All SDKs must migrate from deprecated `transfer_admin` to the two-step `propose_admin` + `accept_admin` pattern.

---

## Before (Deprecated)

```python
# Single-transaction transfer (no longer allowed)
escrow_client.transfer_admin(new_admin_address)
```

**Problem:** One-sided transfer; a typo locks the escrow indefinitely.

---

## After (Required)

### Step 1: Current Admin Proposes

```python
# Current admin nominates successor
escrow_client.propose_admin(new_admin_address)

# Event emitted: AdminProposedEvent(expires_at=now+86400)
```

### Step 2: Successor Accepts (within 24 hours)

```python
# Successor must call accept_admin (requires their signature)
escrow_client.accept_admin()  # caller must be new_admin

# Event emitted: AdminTransferredEvent(accepted_at=now)
```

### Step 3 (Optional): Admin Clears Stale Proposals

```python
# If successor doesn't accept before expiry, admin can manually clear
escrow_client.clear_expired_admin_proposal()
```

---

## New Read-Only Entrypoint

SDKs should expose `get_pending_admin_info()` to check proposal status and deadline **before** attempting acceptance:

```python
pending_info = escrow_client.get_pending_admin_info()
if pending_info is None:
    print("No pending admin proposal")
else:
    print(f"Pending admin: {pending_info.pending_admin}")
    print(f"Expires at: {pending_info.expires_at}")
    
    now = get_ledger_timestamp()
    if now >= pending_info.expires_at:
        print("Proposal has expired!")
    else:
        seconds_left = pending_info.expires_at - now
        print(f"Acceptance window closes in {seconds_left}s")
```

---

## Error Handling

### TransferAdminDeprecated (Error 82)

**Cause:** Caller attempted to use deprecated `transfer_admin` entrypoint.

**Recovery:**
```python
try:
    escrow_client.transfer_admin(new_admin_address)
except EscrowError as e:
    if e.code == 82:  # TransferAdminDeprecated
        print("Error: transfer_admin is deprecated.")
        print("Use propose_admin + accept_admin instead.")
        
        # Correct approach:
        escrow_client.propose_admin(new_admin_address)
        # ... successor later calls accept_admin()
```

### AdminProposalExpired (Error 81)

**Cause:** Successor called `accept_admin()` more than 24 hours after proposal.

**Recovery:**
```python
try:
    escrow_client.accept_admin()
except EscrowError as e:
    if e.code == 81:  # AdminProposalExpired
        print("Error: Proposal has expired.")
        
        # Admin must issue a new proposal
        # (or call clear_expired_admin_proposal, then propose again)
        new_escrow = escrow_client.get_escrow()
        new_escrow.admin.propose_admin(new_admin_address)
```

### NoPendingAdmin (Error 182)

**Cause:** 
- Successor called `accept_admin()` when no proposal is pending, or
- Admin called `clear_expired_admin_proposal()` when no proposal is pending.

**Recovery:**
```python
try:
    escrow_client.accept_admin()
except EscrowError as e:
    if e.code == 182:  # NoPendingAdmin
        print("Error: No pending admin proposal to accept.")
        print("Current admin must call propose_admin first.")
```

---

## Event Changes

### AdminProposedEvent

**New field:** `expires_at` (ledger timestamp)

```python
# Event structure (contractevent)
{
    "name": "adm_prop",
    "invoice_id": Symbol,
    "current_admin": Address,
    "pending_admin": Address,
    "expires_at": u64,  # NEW: when proposal expires
}
```

**Usage:** Indexers and dashboards should consume `expires_at` to show countdown timers to users.

### AdminTransferredEvent

**New field:** `accepted_at` (ledger timestamp when acceptance occurred)

```python
# Event structure (contractevent)
{
    "name": "admin",
    "invoice_id": Symbol,
    "new_admin": Address,
    "accepted_at": u64,  # NEW: acceptance timestamp
}
```

**Usage:** Audit logs should include both proposal and acceptance timestamps.

---

## Proposal Validity Window (24 hours)

| Time | Accept Result | Notes |
|------|---|---|
| Proposed at ledger T | ✅ Accepted | Now < expires_at |
| At ledger T + 23:59 | ✅ Accepted | Still within 24h window |
| At ledger T + 24:00 | ❌ Rejected | Now >= expires_at; AdminProposalExpired |
| At ledger T + 25:00 | ❌ Rejected | Stale; must clear and re-propose |

---

## Recommended SDK API

### High-level convenience method (optional)

```python
def rotate_admin_safe(current_admin, new_admin, timeout_seconds=86400):
    """
    Rotate admin with timeout protection.
    
    Args:
        current_admin: Current admin's signing context
        new_admin: New admin's signing context (or just Address for read)
        timeout_seconds: Max seconds to wait for acceptance (default 24h)
    """
    # Step 1: Current admin proposes
    escrow_client.propose_admin(new_admin.address)
    
    # Step 2: Poll until acceptance or timeout
    start_time = time.time()
    while time.time() - start_time < timeout_seconds:
        pending_info = escrow_client.get_pending_admin_info()
        if pending_info is None:
            return True  # Accepted and cleared
        
        time.sleep(5)  # Poll every 5 seconds
    
    # Timeout: admin can clean up
    if pending_info is not None:
        escrow_client.clear_expired_admin_proposal()
    return False  # Timeout
```

### Low-level operations (required)

- `propose_admin(new_admin_address)`
- `accept_admin()`
- `clear_expired_admin_proposal()`
- `get_pending_admin()` (legacy; still works)
- `get_pending_admin_info()` (new; preferred)

---

## Test Coverage for SDKs

SDKs should add tests for:

1. **Proposal rejection outside 24h window** (AdvanceTime >= 86400s)
2. **Multiple consecutive proposals** (overwrites prior pending state)
3. **Event structure validation** (expires_at field present)
4. **Error code mapping** (82 = TransferAdminDeprecated)
5. **get_pending_admin_info retrieval** (address + expires_at)

---

## Backward Compatibility

| Item | Old Behavior | New Behavior | Breaking? |
|------|--------------|--------------|-----------|
| `transfer_admin(addr)` | Immediate transfer | Error 82 (TransferAdminDeprecated) | ✅ Yes |
| `get_pending_admin()` | Returns Address \| None | Still works (returns Address \| None) | ❌ No |
| `get_pending_admin_info()` | N/A | New entrypoint (returns {address, expires_at} \| None) | ✅ New |
| `AdminProposedEvent` | No expires_at | Includes expires_at | ⚠️ Event structure |
| `AdminTransferredEvent` | No accepted_at | Includes accepted_at | ⚠️ Event structure |

**Migration effort:** Low for most SDKs (just update error handling and event definitions). Recommend rolling out with minor version bump and deprecation warning for `transfer_admin`.

---

## Deployment Guidance

1. **Stage 1 (Breaking):** Deploy contract; `transfer_admin` now fails
2. **Stage 2 (SDK updates):** Release SDK versions with new entrypoints and error handling
3. **Stage 3 (Client migration):** Update integration code to use two-step pattern
4. **Stage 4 (Cleanup):** Remove `transfer_admin` calls from client code

---

## Questions & Support

Refer to:
- **ADR-002 (`docs/adr/ADR-002-auth-boundaries.md`)** — Full design rationale
- **Contract tests (`escrow/src/tests/admin.rs`)** — Boundary test examples
- **Implementation (`ADMIN_HANDOVER_EXPIRY_IMPLEMENTATION.md`)** — Technical details
