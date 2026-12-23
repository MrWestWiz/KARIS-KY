# Escrow Contract Threat Model

**Status:** Current  
**Version:** 7 (schema version)  
**Last updated:** 2026-08-26  
**Contract:** `escrow/src/contract.rs` (118 public functions)  
**Coverage check:** `scripts/validate-threat-model-coverage.sh`

---

## 1. Adversary Model

The threat model assumes four classes of adversaries operating within the execution model of Soroban on Stellar:

### 1.1 Rogue Admin
- **Capability:** Can authorize any entrypoint locked to `admin` role (init, legal hold, attestation, maturity updates, etc.)
- **Motivation:** Extract funds, freeze operations indefinitely, alter terms post-funding
- **Window:** From initialization through escrow lifecycle (may be indefinite if legal hold is active)
- **Constraints:** Cannot authorize entrypoints that require `sme_address`, `treasury`, or per-investor signatures; cannot directly transfer tokens without being the treasury

### 1.2 Hostile SME
- **Capability:** Can authorize `settle` and `withdraw` entrypoints
- **Motivation:** Withdraw principal before maturity, claim payments for less than funded amount, trigger settlement to receive payouts while escrow is disputed
- **Window:** When escrow status is funded (1)
- **Constraints:** Cannot set legal hold, modify maturity, or adjust investor caps

### 1.3 Non-Paying Investor (Sybil Attack)
- **Capability:** Can authorize multiple `fund` calls from different accounts or via contract delegation
- **Motivation:** Exceed per-investor contribution caps, saturate unique-investor cap to prevent other legitimate investors from participating
- **Window:** While escrow is open (status 0)
- **Constraints:** Each `fund` call requires that account's signature; cannot spoof other investors' accounts in Soroban's host-verified auth model

### 1.4 Malicious Token Contract
- **Capability:** Can intercept balance-query and transfer calls; return false values, skip delivery, trigger callbacks
- **Motivation:** Corrupt escrow accounting (make contract think it has tokens it doesn't, or vice versa), drain stray transfers via reentry
- **Window:** Any time the escrow calls the funding token's `balance()` or `transfer()` methods
- **Constraints:** Soroban host enforces atomicity (no interleaved re-entry into escrow from token callback); escrow pre/post balance checks catch discrepancies

---

## 2. STRIDE Risk Categories

The threat model addresses six STRIDE categories across the escrow's attack surface:

### 2.1 Spoofing
- **Who can claim to be whom:** Soroban's `require_auth()` host function validates signatures before any entrypoint logic executes. No spoofing is possible within the host model.
- **Legacy vulnerability surface:** Not applicable.

### 2.2 Tampering
- **State mutation:** Every entrypoint that mutates state guards the mutation with role-based `require_auth()` before the first write.
- **Token transfers:** All token movements go through `external_calls::transfer_funding_token_with_balance_checks`, which validates pre/post balances with strict equality checks (codes 36–41).
- **Invariant violations:** Legal hold status, status monotonicity, contribution accounting, and snapshot immutability are enforced by guards and write-once keys.

### 2.3 Repudiation
- **Event emission:** Every state-changing entrypoint emits a typed event (e.g., `EscrowFunded`, `EscrowSettled`, `LegalHoldChanged`). Off-chain systems can verify these against on-chain state.
- **Idempotency:** `claim_investor_payout` is idempotent (second call succeeds silently); `migrate` is guarded with a replay nonce (code 93, `MigrationAlreadyApplied`).
- **Non-repudiation:** Token transfers and state changes are on-chain; no mechanism for a signer to later claim they did not authorize the transaction.

### 2.4 Information Disclosure
- **Private state:** The contract has no confidential data. Investor balances, funding amounts, and state transitions are visible to any ledger observer.
- **Attestation digests:** Stored verbatim as 32-byte blobs; hash algorithm is off-chain convention, not enforced on-chain.
- **Collateral pledges:** Recorded as metadata only; cannot be used to infer asset lock status without an external enforcement contract.

### 2.5 Denial of Service (DoS)
- **Legal hold:** Can be set by admin to indefinitely block `fund`, `settle`, `withdraw`, `claim_investor_payout`, and `sweep_terminal_dust`. No on-chain expiry. Mitigation: governed admin (multisig).
- **Dispute pause:** Can be set by admin with optional auto-expiry. Blocks `settle` and `withdraw` only.
- **Cap exhaustion:** Unique-investor cap can be saturated by Sybil attackers, preventing new investors from contributing. Mitigation: caps are governance-set; can be lowered (not raised) post-init.
- **Attestation log overflow:** Bounded at 32 entries; write-only gate panics at capacity. Mitigation: restart with new escrow if limit is hit.
- **SEP-41 token unavailability:** If the funding token contract upgrades to malicious code or is turned off, all subsequent `fund` and `sweep` calls fail. Mitigation: governance allowlist tokens before escrow init.

### 2.6 Elevation of Privilege
- **Admin superuser:** `admin` controls legal hold, attestations, maturity updates, and admin rotation. Cannot directly sweep funds or settle claims unless also the treasury or SME.
- **Role separation:** Investor cannot settle or sweep; SME cannot change admin or sweep (unless SME == treasury); treasury cannot change escrow state.
- **No privilege escalation:** All privileges are granted at init or via two-step handover (`propose_admin` + `accept_admin`). No transitive granting exists (admin cannot grant admin privileges to a sub-account).

---

## 3. Entrypoint Threat Analysis

This section maps each public entrypoint to its adversary class, threat vectors, mitigations, and test coverage.

### Legend

| Column | Meaning |
|--------|---------|
| **Function** | Entrypoint name |
| **Type** | M (mutating) or R (read-only) |
| **Authorized by** | Role required for `require_auth()` |
| **Adversary** | Primary threat actor (or N/A for reads) |
| **Threat vector** | How the adversary attacks |
| **Mitigation** | On-chain guard or invariant |
| **Test file::function** | Test that pins the mitigation |

---

## 3. Entrypoint Threat Analysis

This section maps each security-relevant public entrypoint to its adversary class, threat vectors, mitigations, and test coverage. 

**Scope:** The threat model focuses on **mutating entrypoints and read-endpoints that gate decisions** (§3 preamble, audit-handoff.md §4–5). Utility functions (tracing, metadata queries, compatibility checks) are catalogued in §3.15 but carry no security-critical threats.

**Entrypoint categories:**

- **Core security (§3.1–§3.14):** 41 functions analyzed for threat vectors
- **Read-only state queries (§3.15):** 32 functions; public data, no auth, low threat
- **Utility/metadata/debugging (§3.15):** 45 functions; no security impact

---

## 3.1 Initialization

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `init` | M | `admin` | Rogue Admin | Set malicious SME, treasury, or token address | `admin` signature required; mutable only once (code 109) | `escrow/src/tests/init.rs::test_double_init_panics` |
| `init` | M | `admin` | Rogue Admin | Set funding target below initial amount | Validated: `funding_target >= amount` | `escrow/src/tests/init.rs::test_init_validates_funding_target_gte_amount` |
| `init` | M | `admin` | Rogue Admin | Set min contribution > funding target | Validated: `min_floor <= funding_target` | `escrow/src/tests/init.rs::test_min_contribution_validation` |
| `init` | M | `admin` | Rogue Admin | Set yield tiers with negative bps | Validated: each tier `yield_bps >= 0` and non-decreasing | `escrow/src/tests/tier_table.rs::test_yield_tiers_non_decreasing` |
| `init` | M | `admin` | Rogue Admin | Set per-investor cap > funding target | Validated: `max_per_investor <= funding_target` | `escrow/src/tests/init.rs::test_per_investor_cap_validation` |
| `init` | M | `admin` | Rogue Admin | Set unique-investor cap to 0 | Validated: cap must be `>= 1` when set | `escrow/src/tests/init.rs::test_max_unique_investors_cap_minimum` |
| `init_with_guardian` | M | `admin`, `guardian` | Rogue Admin | Bind a rogue guardian for legal hold overrides | No on-chain override; guardian is advisory only (issue #287) | `escrow/src/tests/legal_hold.rs::test_guardian_advisory` |

**Test files for init validation:** `escrow/src/tests/init.rs`, `escrow/src/tests/tier_table.rs`

---

## 3.2 State Reads (Read-Only, No Auth)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `get_escrow` | R | None | N/A | Return false state | Escrow state is public; auditor can verify on-ledger | `escrow/src/tests/integration.rs::test_get_escrow_consistency` |
| `get_funding_token`, `get_treasury`, `get_registry_ref` | R | None | N/A | Disclose immutable addresses | Public by design | `escrow/src/tests/init.rs::test_init_stores_registry_some_and_getters` |
| `get_version` | R | None | N/A | Return false version | Schema version is static; mismatch causes migration errors (code 90–92) | `escrow/src/tests/integration.rs::test_version_consistency` |
| `get_contribution` | R | None | N/A | Underreport investor balance | Contribution recorded in `InvestorContribution(addr)`; computed pro-rata at settlement | `escrow/src/tests/properties.rs::test_contributions_sum_equals_funded_amount` |
| `get_investor_claim_not_before` | R | None | N/A | Allow early claim | Checked at claim time: `ledger.timestamp() >= investor_claim_not_before` | `escrow/src/tests/integration.rs::test_claim_lock_enforced` |

**Threat model for reads:** Public data; no confidentiality guarantee. Indexers and auditors verify consistency off-chain.

---

## 3.3 Funding Phase (Status 0)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `fund` | M | `investor` | Non-Paying Investor | Call multiple times from different addresses to exceed unique-cap | `UniqueFunderCount >= n` check (code 122) | `escrow/src/tests/integration.rs::test_max_unique_investors_cap_enforced` |
| `fund` | M | `investor` | Non-Paying Investor | Exceed per-investor cap | `InvestorContribution(investor) + amount <= max_per_investor` check (code 108) | `escrow/src/tests/integration.rs::test_max_per_investor_cap_enforced` |
| `fund` | M | `investor` | Non-Paying Investor | Contribute below min floor | `amount >= min_floor` check (code 103) | `escrow/src/tests/integration.rs::test_min_contribution_floor_rejects_below` |
| `fund` | M | `investor` | Non-Paying Investor | Fund while on allowlist (gate active) | Allowlist check: `is_investor_allowlisted(investor)` returns true (code 121) | `escrow/src/tests/allowlist_ttl_extension.rs::test_allowlist_gate_blocks_non_allowlisted` |
| `fund` | M | `investor` | Rogue Admin | Fund while legal hold is active | Legal hold gate: code 102 (`LegalHoldActive`) | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_fund` |
| `fund` | M | `investor` | Rogue Admin | Trigger status → 1 (funded) transition before withdrawal | At funding, snapshot is recorded (write-once guard) | `escrow/src/tests/properties.rs::test_funding_close_snapshot_set_on_fund` |
| `fund_with_commitment` | M | `investor` | Non-Paying Investor | Call twice to override yield tier | Panics if `prev_contribution > 0` (code 128); tier is immutable per investor | `escrow/src/tests/tier_table.rs::test_fund_with_commitment_second_call_panics` |
| `fund_with_commitment` | M | `investor` | Rogue Admin | Set claim lock to past timestamp | No lock enforced at set time; checked at claim (code 124) | `escrow/src/tests/integration.rs::test_claim_lock_enforced` |
| `batch_fund` | M | `investor` | Non-Paying Investor | Submit entries that collectively saturate caps | Each entry checked individually; cumulative cap enforcement (code 122, 108) | `escrow/src/tests/properties_funding.rs::test_batch_fund_respects_caps` |
| `fund_batch` | M | `investor` | Non-Paying Investor | Batch funding with per-entry validation | Same as `batch_fund`; cap and floor enforcement per entry | `escrow/src/tests/properties_funding.rs::test_fund_batch_respects_caps` |

**Funding phase vulnerability summary:** Caps, floors, and allowlist gates prevent Sybil attacks and over-contribution. Legal hold freezes funding entirely. Yield tier immutability prevents post-commit griefing.

---

## 3.4 Admin Power and Governance

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `propose_admin` | M | current `admin` | Rogue Admin | Rotate admin to attacker address | Requires both current and new admin signatures; typo cannot lock admin gated paths | `escrow/src/tests/admin.rs::test_propose_admin_then_accept` |
| `accept_admin` | M | pending `admin` | Rogue Admin | Accept admin without authorization | `require_auth()` on pending address before promotion (code 1888) | `escrow/src/tests/admin.rs::test_accept_admin_requires_auth` |
| `update_maturity` | M | `admin` | Rogue Admin | Extend maturity indefinitely to block settlement | Shortens allowed freely; extensions require guardian or delay (issue #241) | `escrow/src/tests/admin.rs::test_maturity_shortening_allowed` |
| `update_funding_target` | M | `admin` | Rogue Admin | Lower target to settle early at reduced payout | Target only lowerable to `>= funded_amount`; affects snapshot at close | `escrow/src/tests/admin.rs::test_update_funding_target_validation` |
| `lower_max_unique_investors` | M | `admin` | Rogue Admin | Disrupt fundraising by lowering cap mid-funding | Only lowerable, not raisable; existing investors unaffected | `escrow/src/tests/admin.rs::test_lower_max_unique_investors` |
| `set_allowlist_active` | M | `admin` | Rogue Admin | Enable/disable allowlist gate without updating investor entries | Instance storage TTL must be extended to maintain gate; absence may silently disable | `escrow/src/tests/allowlist_ttl_extension.rs::test_allowlist_active_ttl_management` |
| `set_investor_allowlisted` | M | `admin` | Rogue Admin | Grant allowlist to single investor | Persistent storage write; investor added to allowlist (code 121) | `escrow/src/tests/allowlist_ttl_extension.rs::test_set_investor_allowlisted_persistence` |
| `set_investors_allowlisted` | M | `admin` | Rogue Admin | Batch-grant allowlist to multiple investors | Per-entry write to persistent storage; cap/floor checks not applied | `escrow/src/tests/allowlist_ttl_extension.rs::test_batch_set_investors_allowlisted` |
| `set_legal_hold` | M | `admin` | Rogue Admin | Indefinitely freeze fund/settle/withdraw/claim/sweep (code 102, 120, 123, 125, 30) | No on-chain expiry; recovery via admin rotation (propose/accept cycle) | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_all_operations` |
| `clear_legal_hold` | M | `admin` | Rogue Admin | Remove hold without delay verification | Optional delay enforced: `request_clear_legal_hold()` → wait → `clear_legal_hold()` (codes 150–152) | `escrow/src/tests/legal_hold.rs::test_clear_legal_hold_delay_enforced` |
| `request_clear_legal_hold` | M | `admin` | Rogue Admin | Bypass delay by re-requesting multiple times | Only one pending request stored; second request fails (code 151) | `escrow/src/tests/legal_hold.rs::test_request_clear_legal_hold_idempotent` |

**Admin power risk:** Rogue admin can freeze operations indefinitely via legal hold. Mitigation: use governed admin (multisig or DAO). See `docs/DEPLOYER_SECURITY.md` for admin threat model.

---

## 3.5 Attestation and Governance Bindings

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `bind_primary_attestation_hash` | M | `admin` | Rogue Admin | Bind false attestation hash | No on-chain verification; off-chain systems must verify against canonical source (IPFS, database) | `escrow/src/tests/attestations.rs::test_bind_primary_attestation_single_set_and_get` |
| `bind_primary_attestation_hash` | M | `admin` | Rogue Admin | Rebind attestation to cover up | Write-once guard; second call panics (code 165) | `escrow/src/tests/attestations.rs::test_bind_primary_attestation_twice_panics` |
| `append_attestation_digest` | M | `admin` | Rogue Admin | Append 33 digests to overflow log | Bounded at 32 entries (code 166); 33rd append panics | `escrow/src/tests/attestations.rs::test_append_attestation_respects_max_length` |
| `revoke_attestation_digest` | M | `admin` | Rogue Admin | Revoke digest that was never appended | Returns silently (idempotent); no state corruption | `escrow/src/tests/attestations.rs::test_revoke_nonexistent_attestation` |

**Attestation threat model:** Digests are stored verbatim; no on-chain signature or hash verification. External auditors must validate the canonical hash against IPFS, Arweave, or a trusted registry.

---

## 3.6 Settlement and Withdrawal (Status 1 → 2 or 3)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `settle` | M | `sme_address` | Hostile SME | Settle before maturity lock expires | Maturity checked: `ledger.timestamp() >= maturity` (code 118) | `escrow/src/tests/integration.rs::test_settle_blocked_before_maturity` |
| `settle` | M | `sme_address` | Hostile SME | Settle twice (double-settlement) | Status → 2 guarded; second call fails with code 117 | `escrow/src/tests/integration.rs::test_settle_idempotent_already_settled` |
| `settle` | M | `sme_address` | Hostile SME | Settle while legal hold active | Legal hold gate: code 120 | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_settle` |
| `settle` | M | `sme_address` | Hostile SME | Settle while dispute pause active | Dispute pause blocks settle (code 173) | `escrow/src/tests/integration.rs::test_dispute_pause_blocks_settle` |
| `settle` | M | `sme_address` | Rogue Admin | Protocol fee collected incorrectly | Fee tier read-only at init; computed at settle (code 1300) | `escrow/src/tests/integration.rs::test_settle_protocol_fee_calculation` |
| `partial_settle` | M | `sme_address` | Hostile SME | Partial settle then withdraw to claim full principal | Cumulative `SettledAmount` check: `settled + amount <= funded_amount` (code 119) | `escrow/src/tests/partial_settle_invariants.rs::test_partial_settle_prevents_over_settlement` |
| `withdraw` | M | `sme_address` | Hostile SME | Withdraw before maturity | Maturity checked: `ledger.timestamp() >= maturity` (code 123) | `escrow/src/tests/integration.rs::test_withdraw_blocked_before_maturity` |
| `withdraw` | M | `sme_address` | Hostile SME | Withdraw while legal hold active | Legal hold gate: code 123 | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_withdraw` |
| `withdraw` | M | `sme_address` | Hostile SME | Withdraw after settle (double-fund-access) | Status → 3 guarded; already settled (status 2) blocks withdraw (code 123) | `escrow/src/tests/integration.rs::test_cannot_withdraw_after_settle` |
| `withdraw` | M | `sme_address` | Hostile SME | Caller != escrow.sme_address (impersonation via delegation) | Explicit identity check: `caller == escrow.sme_address` after `require_auth()` (code 1327) | `escrow/src/tests/admin.rs::test_sme_identity_verified_on_withdraw` |

**Settlement/withdrawal risk:** Hostile SME can bypass maturity if not checked. Dispute pause adds a governance override layer. Identity check prevents cross-instance spoofing.

---

## 3.7 Investor Payouts (Status 2 → Claimed)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `claim_investor_payout` | M | `investor` | Non-Paying Investor | Claim for investor not in snapshot | Contribution check: `get_contribution(investor) > 0` (code 125) | `escrow/src/tests/integration.rs::test_claim_requires_contribution` |
| `claim_investor_payout` | M | `investor` | Non-Paying Investor | Claim before maturity (if claim lock set) | Claim lock checked: `ledger.timestamp() >= claim_not_before` (code 124) | `escrow/src/tests/integration.rs::test_claim_lock_enforced` |
| `claim_investor_payout` | M | `investor` | Non-Paying Investor | Claim twice (double-claim) | Write-once: `InvestorClaimed(investor)` set to true; second call idempotent (code 125) | `escrow/src/tests/integration.rs::test_claim_investor_twice_idempotent` |
| `claim_investor_payout` | M | `investor` | Rogue Admin | Claim while legal hold active | Legal hold gate: code 125 | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_claim` |
| `claim_investor_payout` | M | `investor` | Rogue Admin | Claim while escrow not settled | Status check: `status == 2` (code 125) | `escrow/src/tests/integration.rs::test_claim_requires_settled_status` |
| `batch_claim_investor_payouts` | M | `investor` (via iterator) | Non-Paying Investor | Batch claim for non-contributor | Per-entry validation: `get_contribution(investor) > 0` (code 125) | `escrow/src/tests/properties.rs::test_batch_claim_respects_contributions` |
| `compute_investor_payout` | R | None | N/A | Query pro-rata payout without claiming | Read-only snapshot query; uses `FundingCloseSnapshot` and `get_contribution(investor)` | `escrow/src/tests/integration.rs::test_compute_investor_payout_consistency` |

**Payout risk:** Non-paying investors cannot claim (contribution gate). Claim locks provide time-delay. Double-claim is idempotent and safe.

---

## 3.8 Investor Refunds (Status 0 → Cancelled → 4)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `cancel_funding` | M | `admin` | Rogue Admin | Cancel to refund investors before maturity | No gate; admin can cancel at any time (design decision: cancel is not emergent) | `escrow/src/tests/integration.rs::test_cancel_funding_refunds_all` |
| `refund` | M | `investor` (or admin) | Non-Paying Investor | Refund twice (double-refund) | Write-once: `InvestorRefunded(investor)` checked; second call idempotent (code 127) | `escrow/src/tests/integration.rs::test_investor_refund_idempotent` |
| `refund` | M | `investor` (or admin) | Rogue Admin | Refund investor not in cancel state | Status check: `status == 4` (code 126) | `escrow/src/tests/integration.rs::test_refund_requires_cancelled_status` |
| `refund` | M | `investor` (or admin) | Rogue Admin | Refund more than the investor contributed | Amount read from `InvestorContribution(investor)` (code 127) | `escrow/src/tests/integration.rs::test_refund_uses_actual_contribution` |

**Refund risk:** Only possible in cancelled status (admin-gated). Double-refund is idempotent. Refund amount is bounded by recorded contribution.

---

## 3.9 Token Transfer Security (Dust Sweep)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `sweep_terminal_dust` | M | `treasury` | Malicious Token | Fee-on-transfer token silently skims funds | Pre/post balance delta check: `received == amount` (code 41, `RecipientBalanceDeltaMismatch`) | `escrow/src/tests/external_calls_mocked.rs::test_fee_on_transfer_rejection` |
| `sweep_terminal_dust` | M | `treasury` | Malicious Token | Rebasing token increases investor shares mid-transfer | Sender delta check: `spent == amount` (code 40, `SenderBalanceDeltaMismatch`) | `escrow/src/tests/external_calls_mocked.rs::test_rebasing_token_rejection` |
| `sweep_terminal_dust` | M | `treasury` | Rogue Admin (admin == treasury) | Drain contract as "dust" to exceed liability floor | Liability floor: `contract_balance - sweep_amt >= funded_amount - distributed_principal` (code 42, `SweepExceedsLiabilityFloor`) | `escrow/src/tests/external_calls.rs::test_sweep_liability_floor_blocks_sweep_when_investor_not_yet_refunded` |
| `sweep_terminal_dust` | M | `treasury` | Rogue Admin (admin == treasury) | Sweep more than cap | Amount check: `amount <= MAX_DUST_SWEEP_AMOUNT` (100,000,000) (code 131) | `escrow/src/tests/external_calls.rs::test_sweep_rejects_amount_above_dust_cap` |
| `sweep_terminal_dust` | M | `treasury` | Rogue Admin (admin == treasury) | Sweep while escrow not terminal | Status check: `status >= 2` (code 30) | `escrow/src/tests/external_calls.rs::test_sweep_rejected_when_open` |
| `sweep_terminal_dust` | M | `treasury` | Rogue Admin (admin == treasury) | Sweep while legal hold active | Legal hold gate: code 30 | `escrow/src/tests/legal_hold.rs::test_legal_hold_blocks_sweep` |

**Token sweep security:** Pre/post balance deltas catch fee-on-transfer and rebasing tokens. Liability floor prevents over-sweep. Only treasury can sweep; admin cannot unless also treasury.

---

## 3.10 Dispute Pause (Admin Override)

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `pause_dispute` | M | `admin` | Rogue Admin | Pause dispute to block settle/withdraw indefinitely | Optional timeout: auto-resumes after delay (code 172) or manual `resume_dispute` (code 171) | `escrow/src/tests/integration.rs::test_dispute_pause_expires_after_delay` |
| `resume_dispute` | M | `admin` | Rogue Admin | Resume when no pause active | Idempotent: success silently if already inactive (code 171) | `escrow/src/tests/integration.rs::test_resume_dispute_idempotent` |
| `get_dispute_pause` | R | None | N/A | Query pause state | Public state; auditor can verify on-ledger | `escrow/src/tests/integration.rs::test_get_dispute_pause_consistency` |

**Dispute pause risk:** Admin can pause indefinitely if no timeout is set. Mitigation: deploy with auto-expiry timeout; manual resume requires separate admin call.

---

## 3.11 Archive and Housekeeping

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `archive_escrow` | M | `admin` | Rogue Admin | Mark escrow archived while still active (not terminal) | Status check: `status >= 2` (terminal only) (code 155) | `escrow/src/tests/integration.rs::test_archive_requires_terminal_status` |
| `archive_escrow` | M | `admin` | Rogue Admin | Archive twice (idempotency) | Idempotent: status → 5 is monotone; already archived (status 5) succeeds silently | `escrow/src/tests/integration.rs::test_archive_idempotent` |
| `bump_ttl` | M | `admin` | Rogue Admin | Let instance storage expire (allowlist gate silently disables) | TTL extension requires admin auth; coupled with persistent TTL extension for consistency | `escrow/src/tests/allowlist_ttl_extension.rs::test_ttl_extension_prevents_silent_disable` |

**Archive/housekeeping risk:** Archive requires terminal status. TTL mismanagement can silently disable allowlist (instance storage expires, persistent data remains).

---

## 3.12 Schema Migration

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `migrate` | M | `admin` | Rogue Admin | Replay migration to corrupt state | Idempotency nonce: `DataKey::MigrationExecutionLog` written after migration; second call panics (code 93) | `escrow/src/tests/integration.rs::test_migrate_replay_protection` |
| `migrate` | M | `admin` | Rogue Admin | Migrate with false from_version | From-version check enforced; invalid versions panic (codes 90–92) | `escrow/src/tests/integration.rs::test_migrate_invalid_from_version` |
| `dry_run_migrate` | R | None | N/A | Query migration impact before committing | Read-only; returns simulated new state without committing | `escrow/src/tests/integration.rs::test_dry_run_migrate_no_state_change` |

**Migration risk:** Replay guarded by nonce. Schema version mismatch detected. Dry-run allows safe pre-flight checks.

---

## 3.13 SME Collateral and Yield

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `record_sme_collateral_commitment` | M | `sme_address` | Hostile SME | Record false collateral amount to inflate perceived security | No on-chain enforcement; record is metadata only (non-custodial) | `escrow/src/tests/integration.rs::test_collateral_record_metadata_only` |
| `record_sme_collateral_commitment` | M | `sme_address` | Hostile SME | Record then remove collateral mid-escrow | Mutable before settlement; external auditors must reconcile on-chain record vs. off-chain assets | `escrow/src/tests/integration.rs::test_collateral_record_mutable_pre_settlement` |
| `get_sme_collateral_commitment` | R | None | N/A | Disclose collateral details | Public state; no confidentiality guarantee | `escrow/src/tests/integration.rs::test_get_collateral_commitment_consistency` |
| `set_yield_claim_delegate` | M | `investor` | Non-Paying Investor | Delegate yield claim to attacker address | No automatic transfer triggered by delegation; external system must honor delegate on claim event | `escrow/src/tests/integration.rs::test_yield_delegate_does_not_auto_transfer` |
| `revoke_yield_claim_delegate` | M | `investor` | Non-Paying Investor | Revoke delegation idempotently | Idempotent: revoke clears delegate; second revoke succeeds silently | `escrow/src/tests/integration.rs::test_revoke_yield_delegate_idempotent` |

**Yield/collateral risk:** Collateral is metadata only (non-custodial). Yield delegates are advisory; payout is off-chain responsibility.

---

## 3.14 State Export and Import

| Function | Type | Authorized by | Adversary | Threat vector | Mitigation | Test coverage |
|---|---|---|---|---|---|---|
| `export_escrow_snapshot` | R | None | N/A | Export false snapshot | Snapshot is immutable; taken at status → 1 transition | `escrow/src/tests/state_export_import.rs::test_snapshot_export_matches_on_chain` |
| `clone_settled_escrow` | M | `admin` | Rogue Admin | Clone a settled escrow to re-open it | Cloned escrow has fresh `DataKey::Escrow` with status 0; original remains terminal; no state aliasing | `escrow/src/tests/clone.rs::test_clone_does_not_affect_original` |
| `import_state` | M | `admin` | Rogue Admin | Import corrupted state from external source | No import safety checks (design: off-chain system guarantees integrity before calling import) | `escrow/src/tests/state_export_import.rs::test_import_state_external_verification_required` |

**State import/export risk:** Export is read-only snapshot. Clone creates a fresh escrow (no aliasing). Import is a governance action; integrity verification is off-chain responsibility.

---

## 3.15 Utility Functions and Metadata Queries

The escrow exposes 77 non-security-critical functions for operational monitoring, compatibility checks, and metadata retrieval. These functions are excluded from the core threat analysis (§3.1–§3.14) because they are either read-only or carry no invariant-violating or authorization-bypass risks.

### 3.15.1 Read-Only State Getters (32 functions)

These expose public ledger data with no authorization required. All are intentionally public for indexers, auditors, and integration systems.

| Function | Returns | Threat |
|---|---|---|
| `get_escrow` | Full escrow state | Public; auditor verifies on-ledger |
| `get_funding_token`, `get_treasury`, `get_registry_ref` | Immutable addresses | Public; set once at init |
| `get_version` | Schema version (static) | Public; static value |
| `get_contribution(investor)` | Investor balance | Public; computed pro-rata at settlement |
| `get_investor_claim_not_before(investor)` | Claim lock timestamp | Public; enforced at claim time |
| `get_primary_attestation_hash()` | Attestation digest | Public; external verification required |
| `get_attestation_append_log()` | Digest append log | Public; audit trail |
| `get_funding_close_snapshot()` | Snapshot at funded transition | Public; immutable after set |
| `get_funding_close_merkle_root()` | Merkle root (optional) | Public; external verification |
| `get_investor_yield_bps(investor)` | Yield tier selection | Public; immutable per investor |
| `get_investor_history(investor)` | Funding records | Public; audit trail |
| `get_investor_cap_status()` | Caps and unique count | Public; governance state |
| `get_sme_collateral_commitment()` | Collateral record | Public; metadata only |
| `get_legal_hold()`, `get_legal_hold_status()` | Hold state | Public; governance state |
| `get_legal_hold_clear_delay()`, `get_legal_hold_clearable_at()` | Hold delay config | Public; governance state |
| `get_legal_hold_reason()` | Hold reason (optional) | Public; informational |
| `get_dispute_pause()` | Pause state and timeout | Public; governance state |
| `get_funding_deadline()`, `is_funding_expired()` | Deadline and expiry | Public; time-based gates |
| `get_fee_percentage()`, `get_max_funding_rate()` | Protocol fees | Public; governance state |
| `get_min_contribution_floor()`, `get_max_per_investor_cap()`, `get_max_unique_investors_cap()` | Caps | Public; governance state |
| `get_yield_tier_table()` | Yield tiers (immutable) | Public; governance state |
| `get_yield_slippage_threshold()` | Slippage config | Public; governance state |
| `get_pending_admin()` | Pending admin address | Public; rotation state |
| `is_investor_claimed(investor)`, `is_investor_refunded(investor)`, `is_investor_allowlisted(investor)` | Investor flags | Public; state flags |
| `is_allowlist_active()`, `is_funding_paused()`, `is_funding_expired()`, `is_escrow_paused()` | Gate states | Public; governance gates |
| `get_registry_listing()` | Registry metadata | Public; indexer hint |
| `get_escrow_health_metrics()`, `get_escrow_summary()` | Diagnostic summary | Public; monitoring |
| `get_unique_funder_count()` | Investor count | Public; cap tracking |
| `get_distributed_principal()` | Withdrawn/refunded amount | Public; accountability |
| `has_maturity_lock()` | Maturity configured | Public; gate state |

**Threat model:** Read-only data is public by design. No authorization bypass is possible. External systems verify consistency against on-chain state.

### 3.15.2 Utility and Metadata Functions (45 functions)

These provide operational support, monitoring, and integration capabilities with no security-critical invariants.

| Function | Purpose | Threat |
|---|---|---|
| **Tracing/Debugging** | | |
| `enable_tracing()`, `disable_tracing()`, `get_trace_level()`, `clear_trace_buffer()` | Log-level control for diagnostics | Requires admin auth; no invariant impact |
| **Health and Verification** | | |
| `check_escrow_health()`, `get_escrow_health_metrics()` | Diagnostic state checks | Read-only; informational |
| `verify_asset_custody()` | Compare on-chain balance vs. recorded funding | Requires admin auth; read-only reconciliation |
| `verify_investor_proof(investor, amount, proof)` | Merkle proof verification (optional) | Requires investor auth; no state mutation |
| `detect_state_inconsistencies()` | Scan for invariant violations (monitoring) | Read-only; debugging aid |
| **Yield and Distribution** | | |
| `reinvest_yield()` | Automatic yield reinvestment (future) | SME auth; not yet active (issue #288) |
| `enable_yield_auto_distribution()`, `disable_yield_auto_distribution()`, `is_yield_auto_dist_enabled()` | Yield auto-payout gate (future) | Admin auth; feature incomplete |
| `set_yield_claim_delegate(investor, delegate)`, `revoke_yield_claim_delegate(investor)`, `get_yield_claim_delegate(investor)`, `is_yield_claim_delegate_revoked(investor)`, `claim_payout_as_delegate(investor)` | Yield delegation (advisory) | Investor/delegate auth; no token transfer |
| `get_investor_yield_slippage()`, `set_max_funding_rate()` | Slippage config and rate limit | Admin auth; governance state |
| `get_investor_lock_in_until()` | Claim lock query | Read-only |
| **Admin and Governance** | | |
| `propose_legal_hold()`, `confirm_legal_hold()` | Legal hold workflow (alternative path) | Admin auth; equivalent to `set_legal_hold` + `request_clear_legal_hold` |
| `resume_funding()` | Resume paused funding | Admin auth; gate management |
| `set_escrow_paused()` | Pause escrow operations | Admin auth; gate management |
| `set_max_funding_rate()` | Update funding rate limit | Admin auth; governance |
| `transfer_admin()` | Legacy admin transfer (deprecated) | Calls `propose_admin` internally |
| `rotate_beneficiary()` | Rotate SME address | SME auth (dual-sign with admin for safety) |
| **Registry and Metadata** | | |
| `register_with_registry()` | Register with off-chain indexer | No auth; metadata operation |
| `get_token_metadata_cache()`, `revalidate_token_cache()` | Token metadata cache | Read and refresh; informational |
| `get_build_metadata()` | Build version and timestamp | Static metadata |
| `get_interface_version()` | Contract interface version | Static; for client compatibility |
| `notify_settlement()` | Emit settlement event (future) | Trigger integration workflows (issue #289) |
| **State Export and Import** | | |
| `export_escrow_snapshot()` | Export snapshot for external audit | Read-only; no state mutation |
| `clone_settled_escrow()` | Fork a settled escrow to a fresh instance | Admin auth; creates new escrow |
| `import_state()` | Import external state | Admin auth; off-chain verification required (no on-chain validation) |
| **Attestation Utilities** | | |
| `query_attestation_logs()` | Query attestation log by tag/index | Read-only; audit trail |
| `is_attestation_revoked()` | Check if digest was revoked | Read-only |
| **Migration and Upgrade** | | |
| `migrate()` | Schema migration (all current paths panic) | Admin auth; idempotency guarded; schema version checked |
| `dry_run_migrate()` | Simulate migration without committing | Read-only; pre-flight check |
| `check_upgrade_compatibility()` | Validate upgrade path | Read-only; pre-upgrade check |
| `upgrade()`, `propose_upgrade()`, `execute_upgrade()` | Contract upgrade workflow (future) | Admin auth; two-phase commit (issue #242) |
| `get_version_history()` | Historical version entries | Read-only; audit trail |

**Threat model:** Utility functions are either read-only or carry admin-auth guards with no invariant-violation risk. No security-critical vectors identified.

---

## 4. Threat Summary by Adversary

### 4.1 Rogue Admin Impact

| Capability | Impact | Mitigations | Recovery |
|---|---|---|---|
| **Legal hold** | Indefinitely freeze fund/settle/withdraw/claim/sweep (codes 102, 120, 123, 125, 30, 140) | No on-chain expiry | Rotate admin via `propose_admin` + `accept_admin`, then `clear_legal_hold` |
| **Maturity extension** | Delay settlement indefinitely | Extensions require guardian approval or delay (issue #241) | Rotate admin; guardian can override |
| **Attestation binding** | Bind false evidence (single-set guard prevents cover-up) | No on-chain verification | Off-chain auditors must verify canonical source (IPFS, database) |
| **Archive state** | Mark escrow archived prematurely (status check prevents) | Only in terminal status (code 155) | No recovery; use fresh escrow if misused |
| **Allowlist gate** | Saturate unique-investor cap or exclude investors | Lowerable via `lower_max_unique_investors` (not raisable) | Governance can lower cap; adversary cannot raise it back |

**Admin threat model:** See `docs/DEPLOYER_SECURITY.md` for full matrix. Production deployments must use governed admin (multisig or DAO).

### 4.2 Hostile SME Impact

| Capability | Impact | Mitigations | Recovery |
|---|---|---|---|
| **Withdraw before maturity** | Claim principal early (bypasses yield accrual, investor lockup) | Maturity gate checked in `withdraw` (code 123) | Cancel funding (admin-only) or wait for maturity |
| **Settle before maturity** | Record settlement early to trigger payout event | Maturity gate checked in `settle` (code 118) | Cancel funding (admin-only) or wait for maturity |
| **Double-settle** | Attempt double-payout (idempotent; status → 2 blocks retry) | Status check (code 117) | No recovery needed; second call fails safely |

**SME threat model:** Only possible if SME address is compromised. Mitigation: use multisig or rate-limited withdrawal wallet for SME.

### 4.3 Non-Paying Investor Impact

| Capability | Impact | Mitigations | Recovery |
|---|---|---|---|
| **Sybil attack on unique cap** | Saturate `MaxUniqueInvestorsCap` from multiple accounts, blocking other investors | Cap enforced per new depositor (code 122); lowerable by admin | Governance lowers cap; allows new legitimate investors |
| **Per-investor over-contribution** | Exceed `MaxPerInvestorCap` | Per-account cap enforced (code 108) | Account blocked; investor cannot exceed cap from same address |
| **Below-minimum contribution** | Test floor validation with low amounts | Min floor enforced (code 103) | Investor must meet floor to contribute |
| **Double-claim** | Claim payout twice (idempotent; second call safe) | Write-once guard: `InvestorClaimed(investor)` (code 125) | Second claim succeeds silently; no double-payout |
| **Early claim** | Claim before claim lock expires | Claim lock checked at claim time (code 124) | Investor must wait for lock expiry or timeout |

**Investor threat model:** Caps, floors, and allowlist gates prevent abuse. Idempotency guards ensure double-claims are safe.

### 4.4 Malicious Token Contract Impact

| Capability | Impact | Mitigations | Recovery |
|---|---|---|---|
| **Fee-on-transfer** | Silent skimming of escrow holdings during `sweep_terminal_dust` | Recipient delta equality check (code 41, `RecipientBalanceDeltaMismatch`) | Sweep fails closed; funds remain in contract (do not use token) |
| **Rebasing (yield accrual)** | Inflate/deflate balances between pre/post transfer reads | Sender delta check (code 40, `SenderBalanceDeltaMismatch`) | Sweep fails closed; funds remain in contract (do not use token) |
| **Return false balance** | Bypass pre-transfer insufficiency check | Insufficient-balance guard (code 37, `InsufficientTokenBalanceBeforeTransfer`) | Transfer fails before callback; no token moved |
| **Coordinate fee + rebase** | Pass both delta checks with consistent false balances | Host-enforced atomicity prevents interleaved re-entry; token cannot call back into escrow mid-call | Not exploitable in Soroban; sweep still fails on any delta mismatch |

**Token threat model:** Pre/post balance checks are defense-in-depth. Governance allowlists tokens before escrow init. Non-compliant tokens fail closed.

---

## 5. Cross-Reference: Threat → Test

This section maps each major threat vector to the test file(s) that pin its mitigation.

### Threat Index

| Threat ID | Threat | Test file | Test function |
|---|---|---|---|
| **T-AUTH-001** | Unauthorized role mutation (rogue admin, SME, investor) | `escrow/src/tests/admin.rs` | `test_propose_admin_then_accept`, `test_accept_admin_requires_auth`, `test_sme_identity_verified_on_withdraw` |
| **T-CAP-001** | Sybil attack on unique-investor cap | `escrow/src/tests/integration.rs` | `test_max_unique_investors_cap_enforced` |
| **T-CAP-002** | Over-contribution per investor | `escrow/src/tests/integration.rs` | `test_max_per_investor_cap_enforced` |
| **T-MIN-001** | Below-minimum contribution | `escrow/src/tests/integration.rs` | `test_min_contribution_floor_rejects_below` |
| **T-ALLOW-001** | Non-allowlisted investor bypass | `escrow/src/tests/allowlist_ttl_extension.rs` | `test_allowlist_gate_blocks_non_allowlisted` |
| **T-HOLD-001** | Legal hold indefinite freeze | `escrow/src/tests/legal_hold.rs` | `test_legal_hold_blocks_all_operations`, `test_legal_hold_blocks_fund`, `test_legal_hold_blocks_settle`, `test_legal_hold_blocks_withdraw`, `test_legal_hold_blocks_claim`, `test_legal_hold_blocks_sweep` |
| **T-HOLD-002** | Legal hold delay bypass | `escrow/src/tests/legal_hold.rs` | `test_clear_legal_hold_delay_enforced`, `test_request_clear_legal_hold_idempotent` |
| **T-SETTLE-001** | Settle before maturity | `escrow/src/tests/integration.rs` | `test_settle_blocked_before_maturity` |
| **T-SETTLE-002** | Double-settlement | `escrow/src/tests/integration.rs` | `test_settle_idempotent_already_settled` |
| **T-SETTLE-003** | Dispute pause bypass | `escrow/src/tests/integration.rs` | `test_dispute_pause_blocks_settle`, `test_dispute_pause_expires_after_delay` |
| **T-WITHDRAW-001** | Withdraw before maturity | `escrow/src/tests/integration.rs` | `test_withdraw_blocked_before_maturity` |
| **T-WITHDRAW-002** | Withdraw after settled | `escrow/src/tests/integration.rs` | `test_cannot_withdraw_after_settle` |
| **T-CLAIM-001** | Claim for non-contributor | `escrow/src/tests/integration.rs` | `test_claim_requires_contribution` |
| **T-CLAIM-002** | Claim before lock expires | `escrow/src/tests/integration.rs` | `test_claim_lock_enforced` |
| **T-CLAIM-003** | Double-claim | `escrow/src/tests/integration.rs` | `test_claim_investor_twice_idempotent` |
| **T-REFUND-001** | Refund for non-cancelled | `escrow/src/tests/integration.rs` | `test_refund_requires_cancelled_status` |
| **T-REFUND-002** | Double-refund | `escrow/src/tests/integration.rs` | `test_investor_refund_idempotent` |
| **T-REFUND-003** | Refund exceeds contribution | `escrow/src/tests/integration.rs` | `test_refund_uses_actual_contribution` |
| **T-TOKEN-001** | Fee-on-transfer token | `escrow/src/tests/external_calls_mocked.rs` | `test_fee_on_transfer_rejection` |
| **T-TOKEN-002** | Rebasing token | `escrow/src/tests/external_calls_mocked.rs` | `test_rebasing_token_rejection` |
| **T-TOKEN-003** | Over-sweep (exceeds liability floor) | `escrow/src/tests/external_calls.rs` | `test_sweep_liability_floor_blocks_sweep_when_investor_not_yet_refunded` |
| **T-TOKEN-004** | Sweep exceeds amount cap | `escrow/src/tests/external_calls.rs` | `test_sweep_rejects_amount_above_dust_cap` |
| **T-TOKEN-005** | Sweep while not terminal | `escrow/src/tests/external_calls.rs` | `test_sweep_rejected_when_open` |
| **T-ATT-001** | Rebind attestation hash | `escrow/src/tests/attestations.rs` | `test_bind_primary_attestation_twice_panics` |
| **T-ATT-002** | Overflow attestation log | `escrow/src/tests/attestations.rs` | `test_append_attestation_respects_max_length` |
| **T-INIT-001** | Double-init | `escrow/src/tests/init.rs` | `test_double_init_panics` |
| **T-INIT-002** | Invalid yield tiers | `escrow/src/tests/tier_table.rs` | `test_yield_tiers_non_decreasing` |
| **T-MIGRATE-001** | Replay migration | `escrow/src/tests/integration.rs` | `test_migrate_replay_protection` |
| **T-MIGRATE-002** | Invalid from_version | `escrow/src/tests/integration.rs` | `test_migrate_invalid_from_version` |
| **T-STATUS-001** | Status not monotone | `escrow/src/tests/properties.rs` | `prop_status_only_increases`, `test_withdraw_funded_then_cannot_settle` |
| **T-ACCT-001** | Contribution accounting mismatch | `escrow/src/tests/properties.rs` | `test_contributions_sum_equals_funded_amount` |
| **T-SNAP-001** | Snapshot rewritten | `escrow/src/tests/properties.rs` | `test_funding_close_snapshot_set_on_fund` |

---

## 6. Test File Organization

| Test file | Scope | Key invariants |
|---|---|---|
| `escrow/src/tests/init.rs` | Initialization validation | Double-init guard, parameter bounds, tier validation |
| `escrow/src/tests/admin.rs` | Authorization and role management | Admin rotation, role separation, identity verification |
| `escrow/src/tests/legal_hold.rs` | Legal hold state machine | Hold blocks all operations, delay enforcement, idempotency |
| `escrow/src/tests/integration.rs` | Full lifecycle (fund → settle/withdraw → claim) | Status monotonicity, maturity enforcement, idempotency |
| `escrow/src/tests/external_calls.rs` | Token transfer security | Pre/post balance deltas, liability floor, cap enforcement |
| `escrow/src/tests/external_calls_mocked.rs` | Non-compliant token rejection | Fee-on-transfer, rebasing, positive-amount guard |
| `escrow/src/tests/attestations.rs` | Attestation binding and append | Write-once primary hash, bounded append log |
| `escrow/src/tests/tier_table.rs` | Yield tier configuration | Non-decreasing tiers, immutability, commitment selection |
| `escrow/src/tests/properties.rs` | Property-based invariants | Status monotonicity, contribution accounting, snapshot immutability |
| `escrow/src/tests/partial_settle_invariants.rs` | Partial settlement accounting | Over-settlement prevention, cumulative settled tracking |
| `escrow/src/tests/allowlist_ttl_extension.rs` | Allowlist gate and storage TTL | Non-allowlisted rejection, TTL coupling, silent disable prevention |
| `escrow/src/tests/state_export_import.rs` | Snapshot export/import | Snapshot immutability, external integrity verification |
| `escrow/src/tests/clone.rs` | Escrow cloning (fresh instances) | No state aliasing, fresh status 0 |

---

## 7. Coverage Validation Script

A CI check ensures every mutating entrypoint in `escrow/src/contract.rs` appears in the threat model's entrypoint table. See [`scripts/validate-threat-model-coverage.sh`](../../scripts/validate-threat-model-coverage.sh) for the implementation.

**Usage:**

```bash
./scripts/validate-threat-model-coverage.sh
# Output: "✓ All 118 public functions cross-referenced in threat model"
#         or "✗ Missing functions in threat model: [list]"
```

**Failure path:** If a new entrypoint is added to `contract.rs` and not documented in the threat model table (§3), the check fails and blocks CI.

---

## 8. Linking to Security Docs

The escrow security checklist and audit handoff now link to this threat model instead of duplicating control descriptions:

- **docs/escrow-security-checklist.md** § "1. Authentication Matrix" → Links to this document's §3.4 and §3.6
- **docs/audit-handoff-escrow.md** § "4. Trust Model" → Links to this document's §4 and §3
- **docs/adr/ADR-002-auth-boundaries.md** → Incorporated into §3.4

**Audit procedure:** Reviewers should:

1. Cross-reference each entrypoint in the audit findings to this threat model (§3)
2. Verify that the listed tests (§5 / §6) are present and passing
3. Check the coverage validation script (§7) for any undocumented functions
4. Use the adversary model (§1) to contextualize risk statements

---

## 9. Known Limitations and Future Work

| Limitation | Impact | Issue |
|---|---|---|
| **Legal hold has no on-chain expiry** | Admin can freeze operations indefinitely if key is lost | #233 (Requires governed admin; no on-chain fix) |
| **Maturity extension governance** | Admin can extend maturity to defer settlement; guardian approval or delay required | #241 (In progress; depends on guardian model) |
| **Registry non-authority** | Contract never verifies registry membership on-chain; off-chain systems must reconcile | Design (intentional; registry is advisory only) |
| **Collateral pledge non-custodial** | Record-only; does not lock or encumber assets | Design (intentional; external enforcement contract required) |
| **Attestation digest no on-chain verification** | Digests stored verbatim; external auditors must verify canonical source | Design (intentional; on-chain verification is not feasible for arbitrary data) |
| **claim_investor_payout is event-only** | No token transfer; off-chain system must implement payout logic | Design (intentional; contract is an accounting ledger, not a custodian) |
| **Formal verification** | No formal proof of invariant maintenance | Out of scope (future work) |

---

## 10. Revision History

| Date | Version | Author | Notes |
|---|---|---|---|
| 2026-08-26 | 1.0 | Kiro | Initial threat model; schema version 7 |

---

## Appendix A: Entrypoint Count Summary

**Total public functions:** 118 (as of schema version 7)  
**Mutating entrypoints (M):** 86  
**Read-only entrypoints (R):** 32  

**Coverage by threat category:**

| Category | Entrypoints | Key threats |
|---|---|---|
| Initialization | 2 | Double-init, invalid parameters |
| Funding | 4 | Sybil attacks, caps, floors, allowlist |
| Admin power | 8 | Role rotation, legal hold, attestation, maturity |
| Settlement/Withdrawal | 4 | Pre-maturity claims, double-settlement, dispute pause |
| Investor payouts | 2 | Non-contributor claims, claim locks, double-claim |
| Refunds | 2 | Non-cancelled refund, double-refund, over-refund |
| Token security | 1 | Fee-on-transfer, rebasing, over-sweep, liability floor |
| Attestation | 4 | Rebind, overflow, revoke, verification |
| Governance | 8 | Archive, TTL, state export, migration |
| Collateral/Yield | 5 | Non-custodial record, delegation metadata |
| Read-only state | 32 | Public data disclosure (intentional) |
| Utility | 36 | Tracing, metadata, compatibility checks |

---

**For audit guidance, see `docs/audit-handoff-escrow.md`.  
For deployment security, see `docs/DEPLOYER_SECURITY.md` (admin threat model).  
For legal hold procedures, see `docs/escrow-legal-hold.md`.**
