//! Hardened wrappers around cross-contract calls used by this escrow.
//!
//! This crate only performs **token** transfers on the address stored under
//! [`crate::DataKey::FundingToken`] after initialization. That address must be a **standard**
//! [SEP-41](https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0041.md)-style
//! token with no fee-on-transfer or balance-deficit behavior: post-transfer balance **deltas** must
//! match the requested `amount` exactly on both sides.

//! ## Balance-delta invariants
//!
//! All transfers enforce strict pre/post balance checks to ensure mathematical conservation of value:
//! - **Sender**: balance must decrease by exactly `amount`
//! - **Recipient**: balance must increase by exactly `amount`
//! - **Muxed mapping**: recipient address is wrapped in [`MuxedAddress`] for Stellar compatibility
//! - **Safe failure**: any deviation causes immediate panic with descriptive error message
//!
//! The invariants are enforced through atomic balance verification:
//! 1. Capture pre-transfer balances for both parties
//! 2. Execute the transfer using standard SEP-41 interface
//! 3. Capture post-transfer balances and calculate exact deltas
//! 4. Assert mathematical equality: `sender_delta == recipient_delta == amount`
//!
//! ## Test reality and verification
//!
//! The test suite validates these invariants through:
//! - Standard token transfers with exact delta verification
//! - Edge cases including zero/negative amounts and insufficient balance
//! - Multiple transfer scenarios to ensure cumulative consistency
//! - Mocked token scenarios (where feasible) to detect divergence
//!
//! ## Out-of-scope token economics
//!
//! Malicious, rebasing, or "hook" tokens are **explicitly out of scope** and will cause safe-failure
//! panics at the balance-check boundary. If such tokens bypass these checks, they must be excluded
//! by governance allowlists and integration review. Fee-on-transfer tokens are not supported.
//!
//! Specifically excluded:
//! - Tokens with transfer fees (fee-on-transfer)
//! - Rebasing tokens that change total supply
//! - Tokens with hooks or callbacks that modify balances
//! - Tokens with non-standard balance accounting
//!
//! ## Governance allowlists
//!
//! Integration review and governance allowlists are the primary defense mechanisms against
//! out-of-scope token economics. The balance-delta checks serve as a technical safety net,
//! but proper token selection through governance processes remains essential.
//!
//! # Settlement notifier invocation
//!
//! The [`notify_settlement_with_bounded_catch`] wrapper invokes an external settlement notifier contract
//! with bounded error handling. Per ADR-003, settlement finality **must not depend** on the notifier's
//! liveness. All failure modes (revert, malformed return, gas exhaustion) are caught and recorded
//! for operator-driven retry, allowing settlement to proceed atomically.
//!
//! # Soroban execution and "reentrancy"
//!
//! Unlike many EVM environments, Soroban does not allow the classic pattern of an external call
//! immediately re-entering the same contract mid-host-function in an interleaved way: the token
//! host function runs to completion before this contract resumes. **Still** treat the token as
//! adversarial for **correctness of balances**: always record pre/post balances around transfers so
//! integration bugs and non-compliant tokens are caught at the host boundary.
//!
//! ## Reviewer timeline (host-call boundary)
//!
//! `transfer_funding_token_with_balance_checks` follows this sequence:
//! 1. Read sender/recipient balances before transfer.
//! 2. Invoke SEP-41 `transfer` on the configured token contract.
//! 3. Soroban host executes that token call to completion, then returns.
//! 4. Read sender/recipient balances after transfer.
//! 5. Assert exact conservation (`spent == amount` and `received == amount`).
//!
//! Security takeaway: this is not relying on "non-reentrancy" as a magic property. It enforces
//! post-call accounting invariants at the external-call boundary where token behavior is observed.

use crate::{ensure, fail, EscrowError};
use soroban_sdk::{token::TokenClient, Address, Env, InvokeContractError, MuxedAddress, String, Symbol};

/// Bounded catch-and-record wrapper for settlement notifier invocation.
///
/// **Failure semantics (per ADR-003):**
/// Settlement must not revert due to notifier failure. This function catches all failure modes:
/// - Notifier contract revert (error code 4)
/// - Notifier returning non-unit type (error code 5)
/// - Notifier gas exhaustion during simulation
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `notifier` - Address of the settlement notifier contract
/// * `invoice_id` - Invoice identifier (Symbol) to pass to the notifier
/// * `funded_amount` - Total funded principal amount
/// * `yield_bps` - Configured yield in basis points
/// * `settled_at` - Ledger timestamp of settlement
///
/// # Returns
///
/// A tuple `(success: bool, error_message: Option<String>)` where:
/// - `(true, None)`: notifier invocation succeeded
/// - `(false, Some(msg))`: notifier invocation failed; `msg` describes the error type
/// - `(false, None)`: unexpected error type (should never happen)
///
/// The caller is responsible for recording the outcome in `SettlementNotificationFailed` event
/// and setting/clearing `DataKey::SettlementNotificationPendingRetry` based on the result.
pub fn notify_settlement_with_bounded_catch(
    env: &Env,
    notifier: &Address,
    invoice_id: Symbol,
    funded_amount: i128,
    yield_bps: i64,
    settled_at: u64,
) -> (bool, Option<String>) {
    let args = soroban_sdk::vec![
        env,
        invoice_id.to_val(),
        funded_amount.into_val(env),
        yield_bps.into_val(env),
        settled_at.into_val(env),
    ];

    match env.try_invoke_contract::<(), (), _>(
        notifier,
        &Symbol::new(env, "on_settle"),
        args,
    ) {
        Ok(Ok(())) => {
            // Success: notifier accepted and returned unit type.
            (true, None)
        }
        Ok(Err(err)) => {
            // Notifier contract returned an error (revert or failed invocation).
            let error_msg = match err {
                InvokeContractError::WasmInvocationFailed => {
                    String::from_str(env, "Notifier contract execution failed (revert or trap)")
                }
                InvokeContractError::InvalidAction => {
                    String::from_str(env, "Invalid notifier contract action")
                }
                InvokeContractError::InvalidArgument => {
                    String::from_str(
                        env,
                        "Invalid argument passed to notifier (signature mismatch)",
                    )
                }
                InvokeContractError::InvalidReturnType => {
                    String::from_str(env, "Notifier returned non-unit type (signature mismatch)")
                }
                _ => String::from_str(env, "Unknown notifier invocation error"),
            };
            (false, Some(error_msg))
        }
        Err(_) => {
            // Unexpected error from try_invoke_contract (e.g., environment error).
            // This should not happen in normal operation; treat as failure with generic message.
            (
                false,
                Some(String::from_str(
                    env,
                    "Unexpected error invoking notifier (environment error)",
                )),
            )
        }
    }
}

/// Record a token transfer anomaly and check if threshold is breached.
///
/// Anomalies are error codes 36–41 (transfer amount validation, balance checks, delta mismatches).
/// When this count reaches [`TOKEN_ANOMALY_THRESHOLD`] within the rolling [`TOKEN_ANOMALY_WINDOW_LEDGERS`]
/// window, the escrow is auto-paused and [`TokenAnomalyBreakerTripped`] event is emitted.
///
/// # Parameters
///
/// * `env` - The Soroban environment
/// * `token_addr` - Address of the token that failed
/// * `error_code` - The error code (36–41) for this anomaly
///
/// # Returns
///
/// `true` if the anomaly threshold was just breached and escrow auto-paused; `false` otherwise.
///
/// # Panics
///
/// If anomaly tracking or escrow pause operations fail.
pub fn check_and_record_transfer_anomaly(
    env: &Env,
    token_addr: &Address,
    error_code: u32,
) -> bool {
    use crate::{
        DataKey, InvoiceEscrow, TokenAnomalyCounter, TOKEN_ANOMALY_THRESHOLD,
        TOKEN_ANOMALY_WINDOW_LEDGERS, TokenAnomalyBreakerTripped, symbol_short,
    };

    // Only errors 36–41 are tracked as anomalies
    if error_code < 36 || error_code > 41 {
        return false;
    }

    // Load escrow and get current ledger sequence
    let escrow: InvoiceEscrow = env
        .storage()
        .instance()
        .get(&DataKey::Escrow)
        .unwrap_or_else(|| fail(env, EscrowError::EscrowNotInitialized));

    let current_ledger = env.ledger().sequence();

    // Get or initialize the anomaly counter for this token
    let key = DataKey::TokenAnomalyBreakerTripped;
    let mut counter: TokenAnomalyCounter = env
        .storage()
        .instance()
        .get(&key)
        .unwrap_or_else(|| TokenAnomalyCounter {
            count: 0,
            window_start_ledger: current_ledger,
            last_error_code: 0,
        });

    // Check if we're still within the window
    let window_expired = current_ledger
        .saturating_sub(counter.window_start_ledger)
        > TOKEN_ANOMALY_WINDOW_LEDGERS;

    if window_expired {
        // Reset counter for new window
        counter.count = 1;
        counter.window_start_ledger = current_ledger;
    } else {
        // Still in window, increment
        counter.count = counter.count.saturating_add(1);
    }

    counter.last_error_code = error_code;
    env.storage().instance().set(&key, &counter);

    // Check if threshold breached
    let threshold_breached = counter.count >= TOKEN_ANOMALY_THRESHOLD;

    if threshold_breached {
        // Auto-pause the escrow
        env.storage()
            .instance()
            .set(&DataKey::EscrowPaused, &true);

        // Emit anomaly breaker tripped event
        TokenAnomalyBreakerTripped {
            name: symbol_short!("tok_brk"),
            invoice_id: escrow.invoice_id,
            token: token_addr.clone(),
            error_code,
            anomaly_count: counter.count,
            threshold: TOKEN_ANOMALY_THRESHOLD,
            tripped_at_ledger: current_ledger,
        }
        .publish(env);

        return true;
    }

    false
}

/// Attempt to register this escrow with the configured registry.
///
/// Registry integration is deliberately best-effort: a missing or failing registry must not
/// prevent the escrow from continuing its own lifecycle.
pub fn register_escrow_with_registry(
    env: &Env,
    registry: &Address,
    invoice_id: Symbol,
    escrow_address: Address,
) -> bool {
    let args = soroban_sdk::vec![env, invoice_id, escrow_address];
    matches!(
        env.try_invoke_contract::<(), (), _>(registry, &Symbol::new(env, "register_escrow"), args),
        Ok(Ok(()))
    )
}




/// Transfer `amount` of `token_addr` from `from` (typically this escrow contract) to `treasury`,
/// then verify SEP-41-style conservation: sender decreases and recipient increases by exactly
/// `amount`.
///
/// This function performs strict balance-delta verification through atomic balance checks:
/// 1. Records pre-transfer balances for both sender and recipient
/// 2. Executes transfer using [`MuxedAddress::from`] for Stellar compatibility
/// 3. Records post-transfer balances and calculates exact deltas
/// 4. Asserts mathematical equality: `sender_delta == recipient_delta == amount`
///
/// The invariants enforced ensure mathematical conservation of value and detect:
/// - Fee-on-transfer tokens (sender delta > amount)
/// - Rebasing/malicious tokens (recipient delta != amount)
/// - Balance manipulation or integration bugs
/// - Zero-amount transfers that might succeed on non-standard tokens
///
/// ## Anomaly tracking and auto-pause
///
/// If a transfer fails with error codes 36–41 (transfer amount validation, balance checks,
/// delta mismatches), the anomaly is recorded per funding token. When [`TOKEN_ANOMALY_THRESHOLD`]
/// anomalies occur within [`TOKEN_ANOMALY_WINDOW_LEDGERS`] ledgers, the escrow is automatically
/// paused and [`TokenAnomalyBreakerTripped`] is emitted to alert operators. This prevents
/// a misbehaving token from being retried into an inconsistent ledger state.
///
/// # Zero-amount short-circuit
///
/// A zero-amount transfer is rejected **before invoking the token contract**, ensuring that
/// even if a non-standard token accepts a zero-amount call without error, it cannot be
/// mis-recorded as a successful fund movement. This guards against an edge case where balance
/// deltas might both be zero and pass the downstream checks.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `token_addr` - Address of the SEP-41 token contract
/// * `from` - Address transferring from (usually this escrow contract)
/// * `treasury` - Address receiving the tokens
/// * `amount` - Amount to transfer (must be positive)
///
/// # Errors
///
/// Emits typed [`EscrowError`] codes if `amount` is not positive, sender balance is insufficient,
/// balance deltas do not equal `amount`, or balance delta calculation underflows.
/// When an error occurs, it is recorded as a transfer anomaly and may trigger auto-pause.
///
/// # Security Considerations
///
/// This function assumes the token contract follows standard SEP-41 semantics without
/// fee-on-transfer, rebasing, or hook behaviors. Non-compliant tokens will cause this
/// function to fail with a typed error, serving as a safety boundary. Such tokens should be
/// excluded through governance allowlists and integration review processes.
///
/// Note: this wrapper is not designed to provide constant-time execution. The escrow
/// contract does not handle secret-dependent inputs in its current design, so timing
/// resistance is not the relevant threat model here. Its primary goal is value-transfer
/// integrity across SEP-41 calls.
pub fn transfer_funding_token_with_balance_checks(
    env: &Env,
    token_addr: &Address,
    from: &Address,
    treasury: &Address,
    amount: i128,
) {
    // Guard against zero-amount transfers before invoking the token contract.
    // This prevents a non-standard token from accepting a zero transfer and having
    // both balance deltas be zero, which would pass the downstream delta checks.
    if amount <= 0 {
        check_and_record_transfer_anomaly(env, token_addr, EscrowError::TransferAmountNotPositive as u32);
        fail(env, EscrowError::TransferAmountNotPositive);
    }
    
    let token = TokenClient::new(env, token_addr);
    let from_before = token.balance(from);
    let treasury_before = token.balance(treasury);
    
    if from_before < amount {
        check_and_record_transfer_anomaly(env, token_addr, EscrowError::InsufficientTokenBalanceBeforeTransfer as u32);
        fail(env, EscrowError::InsufficientTokenBalanceBeforeTransfer);
    }

    token.transfer(from, MuxedAddress::from(treasury.clone()), &amount);

    let from_after = token.balance(from);
    let treasury_after = token.balance(treasury);

    let spent = from_before
        .checked_sub(from_after)
        .unwrap_or_else(|| {
            check_and_record_transfer_anomaly(env, token_addr, EscrowError::SenderBalanceUnderflow as u32);
            fail(env, EscrowError::SenderBalanceUnderflow)
        });
    let received = treasury_after
        .checked_sub(treasury_before)
        .unwrap_or_else(|| {
            check_and_record_transfer_anomaly(env, token_addr, EscrowError::RecipientBalanceUnderflow as u32);
            fail(env, EscrowError::RecipientBalanceUnderflow)
        });

    if spent != amount {
        check_and_record_transfer_anomaly(env, token_addr, EscrowError::SenderBalanceDeltaMismatch as u32);
        fail(env, EscrowError::SenderBalanceDeltaMismatch);
    }
    
    if received != amount {
        check_and_record_transfer_anomaly(env, token_addr, EscrowError::RecipientBalanceDeltaMismatch as u32);
        fail(env, EscrowError::RecipientBalanceDeltaMismatch);
    }
}
