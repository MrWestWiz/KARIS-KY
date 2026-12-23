# ADR-002: Authorization Boundaries

**Status:** Accepted  
**Date:** 2026-03-28  
**Updated:** 2026-04-10 (admin proposal expiry & boundaries)  
**Refs:** `escrow/src/lib.rs` — `init`, `fund`, `settle`, `withdraw`, `claim_investor_payout`, `sweep_terminal_dust`, `set_legal_hold`, `propose_admin`, `accept_admin`, `clear_expired_admin_proposal`

---

## Context

Multiple principals interact with the escrow (admin, SME, investors, treasury). Each entrypoint must enforce exactly the right `require_auth()` call so no role can act outside its boundary.

## Decision

| Entrypoint | Required signer |
|---|---|
| `init` | `admin` |
| `fund`, `fund_with_commitment` | `investor` (per-call) |
| `settle` | `sme_address` |
| `withdraw` | `sme_address` (verified: caller == escrow.sme_address after require_auth) |
| `claim_investor_payout` | `investor` |
| `sweep_terminal_dust` | `treasury` (immutable after init) |
| `set_legal_hold`, `clear_legal_hold` | `admin` |
| `update_funding_target`, `update_maturity`, `migrate` | `admin` |
| `propose_admin` | current `admin` |
| `accept_admin` | pending admin stored in `DataKey::PendingAdmin` |
| `clear_expired_admin_proposal` | current `admin` |
| `record_sme_collateral_commitment` | `sme_address` |

## Admin Handover State Machine

The admin transfer follows a **two-step proposal-and-acceptance pattern** with time-bounded validity:

1. **Current admin calls `propose_admin(new_admin)`:**
   - Stores `new_admin` in `DataKey::PendingAdmin`
   - Records expiry timestamp in `DataKey::PendingAdminExpiresAt` (now + `ADMIN_PROPOSAL_TTL_SECS` = 24 hours)
   - Emits `AdminProposedEvent` with expiry timestamp
   - **Admin authority does not change**

2. **Nominated address calls `accept_admin()`:**
   - Checks that proposal has not expired (now < `PendingAdminExpiresAt`)
   - Rejects with `AdminProposalExpired` if stale
   - Requires `new_admin`'s authorization
   - On success: promotes pending address into `InvoiceEscrow::admin` and clears both proposal storage keys
   - Emits `AdminTransferredEvent` with acceptance timestamp
   - **Admin authority changes only here**

3. **Optional cleanup:** Current admin may call `clear_expired_admin_proposal()` to revoke a stale proposal without waiting for auto-expiry.

### Proposal expiry behavior

- Stale proposals are **not** automatically garbage-collected; they remain until:
  - Successfully accepted by the pending admin
  - Explicitly cleared by the current admin via `clear_expired_admin_proposal()`
  - A new `propose_admin()` call overwrites the pending state
- On `accept_admin()` attempt after expiry, the call fails with typed error `AdminProposalExpired` instead of silently promoting the stale address.

### Security implications

- **No single-transaction bypass:** `transfer_admin` is deprecated and raises `TransferAdminDeprecated` (error 82). The two-step pattern is now mandatory.
- A typo'd nomination (e.g., wrong address) requires only a new `propose_admin()` call to correct — the pending state is overwritten and the escrow's admin does not lock.
- An acceptance window of 24 hours balances operational convenience against indefinite exposure (a hostile or negligent successor cannot hold the escrow hostage forever).

## Consequences

- A compromised investor key cannot settle or sweep funds.
- A compromised SME key cannot change the admin or sweep dust.
- **SME identity verification:** `withdraw` explicitly verifies that the caller is the registered SME address (`caller == escrow.sme_address`) after `require_auth()` succeeds. This prevents confusion from cross-calling multiple escrow instances or unauthorized invocation where auth could be spoofed through contract-account delegation.
- Treasury auth on `sweep_terminal_dust` means the admin cannot drain the contract as "dust" unless it is also the treasury.
- Legal hold can only be set/cleared by admin, so governance controls compliance freezes.
- **Admin handover is intentionally ponderous:** both current and successor must explicitly authorize; a single-transaction bypass is impossible. A typo cannot lock admin paths indefinitely.
- Admin authority changes only after both parties have confirmed their intent: current admin proposes, successor accepts, within a 24-hour window.
- Stale proposals can be cleaned up by the admin or fail safely on acceptance attempt.

## Rejected alternatives

- **Admin can do everything:** creates a single point of failure; role separation limits blast radius.
- **No treasury auth on sweep:** would let anyone trigger dust transfers once terminal; treasury auth is a cheap extra gate.
- **Unlimited proposal TTL:** an indefinite acceptance window exposes the escrow to stale, abandoned, or compromised nominees indefinitely.
- **Single-transaction `transfer_admin`:** enables typo'd or hostile transfers to complete unilaterally without confirmation from the successor.
- **Auto-garbage-collect on expiry:** requires expensive iteration over storage on every proposal check; explicit cleanup is cheaper and more transparent.

## Testing & boundary verification

Proposal expiry is tested at boundary ledger timestamps:
- `accept_admin()` succeeds when now < expires_at
- `accept_admin()` fails with `AdminProposalExpired` when now >= expires_at
- Tests in `escrow/src/tests/admin.rs` verify ±1 ledger second boundary conditions and multiple consecutive proposals.
