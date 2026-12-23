/// Upper bound on [`LiquifactEscrow::append_attestation_digest`] entries to keep storage bounded.
/// Revocation via [`LiquifactEscrow::revoke_attestation_digest`] does not consume a slot.
pub const MAX_ATTESTATION_APPEND_ENTRIES: u32 = 32;

/// Upper bound on reinvestment audit log entries to keep storage bounded.
pub const MAX_REINVESTMENT_AUDIT_ENTRIES: u32 = 100;

/// Upper bound on [`DataKey::InvestorFundingHistory`] entries per investor to keep
/// per-address persistent storage bounded. Once reached, further checkpoints are not
/// appended (existing history is preserved; see [`LiquifactEscrow::get_investor_history`]).
pub const MAX_INVESTOR_HISTORY_ENTRIES: u32 = 128;

/// Upper bound on [`DataKey::AdminRoles`] entries to keep instance storage/CPU bounded.
pub const MAX_ADMIN_ROLES: u32 = 16;

/// Upper bound on [`MultisigPolicy::signers`] to keep instance storage/CPU bounded.
pub const MAX_MULTISIG_SIGNERS: u32 = 16;

/// Upper bound on [`MultisigPolicy::operations`] to keep instance storage/CPU bounded.
pub const MAX_MULTISIG_OPERATIONS: u32 = 16;

/// Upper bound on batch allowlist mutation entries to keep storage/CPU bounded.
/// Mirrors the spirit of `MAX_ATTESTATION_APPEND_ENTRIES` to limit per-call work.
pub const MAX_INVESTOR_ALLOWLIST_BATCH: u32 = 32;

/// Upper bound on [`LiquifactEscrow::fund_batch`] entries to keep storage/CPU bounded.
/// Mirrors the spirit of `MAX_ATTESTATION_APPEND_ENTRIES` to limit per-call work.
pub const MAX_FUND_BATCH: u32 = 50;

/// Upper bound on [`LiquifactEscrow::batch_claim_investor_payouts`] entries per call, to keep
/// storage/CPU bounded. Mirrors the spirit of `MAX_ATTESTATION_APPEND_ENTRIES`.
pub const MAX_BATCH_CLAIM: u32 = 50;

/// Number of bucketing shards for investor contribution aggregates (256 buckets).
///
/// Buckets partition investor addresses by `hash(address) % INVESTOR_BUCKET_COUNT`
/// so that dashboards can compute total funded >= sigma buckets in O(256) instance reads
/// instead of iterating over all per-investor persistent `InvestorContribution` keys.
///
/// The bucket count is chosen as a power-of-two for fast modulo with bit-masking
/// and provides a good balance between write overhead (+1 instance write per fund)
/// and read granularity for aggregate queries.
pub const INVESTOR_BUCKET_COUNT: u32 = 256;

/// Absolute backstop ceiling for [`LiquifactEscrow::sweep_terminal_dust`] per call
/// (base units of the funding token).
///
/// When no [`crate::types::TokenMetadataCache`] is available this constant is the sole ceiling.
/// When the cache *is* present the effective ceiling is
/// `min(dust_sweep_ceiling_for_decimals(decimals), MAX_DUST_SWEEP_AMOUNT)`, so this value caps
/// the decimals-aware policy result regardless of asset configuration.
pub const MAX_DUST_SWEEP_AMOUNT: i128 = 100_000_000;

/// Policy divisor for the decimals-aware dust-sweep ceiling: 0.1% of one full token unit.
///
/// When the [`crate::types::TokenMetadataCache`] is populated, the effective per-call sweep
/// ceiling is computed as:
///
/// ```text
/// scaled_unit = 10 ^ decimals
/// policy_ceiling = scaled_unit / DUST_SWEEP_POLICY_PERMILLE   (integer division)
/// effective_ceiling = min(policy_ceiling, MAX_DUST_SWEEP_AMOUNT)
/// ```
///
/// For the common case of 7-decimal Stellar USDC: `10_000_000 / 1000 = 10_000` base units
/// (0.001 USDC, ~0.0001 USD at par). For 2-decimal tokens: `100 / 1000 = 0` -> backstop
/// kicks in and the full [`MAX_DUST_SWEEP_AMOUNT`] applies. Hostile zero-decimal tokens are
/// also handled safely via the backstop.
///
/// The permille divisor is chosen so that the ceiling is always a small fraction of one token
/// unit, preventing a single sweep from draining a material principal amount even when
/// `decimals` is misconfigured.
pub const DUST_SWEEP_POLICY_PERMILLE: i128 = 1_000;

/// Compute the effective per-call dust-sweep ceiling given the token's decimal places.
///
/// Returns `min(10^decimals / DUST_SWEEP_POLICY_PERMILLE, MAX_DUST_SWEEP_AMOUNT)`.
///
/// # Overflow and hostile-value safety
///
/// - `decimals == 0` or very low decimal tokens (1-2): integer division yields 0 or a very
///   small value; the function returns [`MAX_DUST_SWEEP_AMOUNT`] as a floor so the backstop
///   always provides a usable bound.
/// - `decimals >= 39`: `10^decimals` overflows `i128`; [`i128::checked_pow`] returns `None`
///   and the function safely falls back to the backstop.
/// - Any value in `1..=38`: computes normally; the final `min` pins the result at or below
///   the absolute backstop.
pub fn dust_sweep_ceiling_for_decimals(decimals: u32) -> i128 {
    // 10^decimals with overflow protection.
    match (10i128).checked_pow(decimals) {
        Some(unit) => {
            let policy = unit / DUST_SWEEP_POLICY_PERMILLE;
            if policy == 0 {
                // Very low decimals (0-2) produce zero via integer division; use backstop.
                MAX_DUST_SWEEP_AMOUNT
            } else {
                policy.min(MAX_DUST_SWEEP_AMOUNT)
            }
        }
        None => {
            // Overflow (decimals >= 39): fall back to backstop.
            MAX_DUST_SWEEP_AMOUNT
        }
    }
}

/// Maximum allowed dispute pause duration in seconds (14 days).
///
/// Guards against indefinite admin locks and ensures disputes can be escalated to governance
/// within a bounded operational window. This aligns with standard business dispute resolution
/// SLAs in invoice finance (typically 3-15 days).
///
/// A pause duration exceeding this value will fail with [`EscrowError::DisputePauseDurationExceedsMax`].
pub const MAX_DISPUTE_PAUSE_DURATION_SECS: u64 = 14 * 24 * 60 * 60; // 1,209,600 seconds

/// Maximum UTF-8 byte length for the invoice `String` at init (matches Soroban [`Symbol`] max).
pub const MAX_INVOICE_ID_STRING_LEN: u32 = 32;

/// Minimum instance storage TTL extension horizon for time-sensitive escrow entries.
///
/// `bump_ttl` extends instance-storage entries to avoid rent/archival edge cases when
/// maturity/claim locks are far in the future.
///
/// Named as a constant so operators can reason about and audit the threshold.
pub const INSTANCE_TTL_MIN_EXTENSION_LEDGERS: u32 = 60 * 60; // Approx. 1h at 1 ledger/sec.

/// Minimum persistent storage TTL extension horizon for per-investor allowlist entries.
///
/// When the escrow uses the allowlist gate, investor funding depends on persistent entries.
/// Extending persistent allowlist TTL reduces the risk of silent allowlist disablement.
pub const PERSISTENT_TTL_MIN_EXTENSION_LEDGERS: u32 = 60 * 60; // Approx. 1h at 1 ledger/sec.

/// Upper bound on [`LiquifactEscrow::bump_ttl`]'s `allowlisted` entries per call.
///
/// Each entry costs 5 `extend_ttl` host calls (`InvestorAllowlisted`, `InvestorContribution`,
/// `InvestorEffectiveYield`, `InvestorClaimNotBefore`, `InvestorClaimed`); an unbounded vector
/// risks exceeding the transaction's CPU/resource budget with no partial progress. Mirrors
/// [`MAX_INVESTOR_ALLOWLIST_BATCH`] to limit per-call work.
pub const MAX_TTL_BUMP_BATCH: u32 = 32;

/// Maximum UTF-8 byte length for a snapshot name (must fit in Soroban Symbol).
pub const MAX_SNAPSHOT_NAME_LEN: u32 = 32;

/// Upper bound on state snapshots to keep storage bounded and prevent abuse.
/// Admin may create at most this many named snapshots per escrow instance.
pub const MAX_STATE_SNAPSHOTS: u32 = 16;

/// Pending legal-hold proposals expire one hour after admin authorization.
pub const LEGAL_HOLD_PROPOSAL_TTL_SECS: u64 = 3_600;

/// Pending admin proposals expire 24 hours after the current admin nominates a successor.
/// Stale proposals are rejected on [`LiquifactEscrow::accept_admin`] attempt.
pub const ADMIN_PROPOSAL_TTL_SECS: u64 = 24 * 60 * 60; // 86_400 seconds
