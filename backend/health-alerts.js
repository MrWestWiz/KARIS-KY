const ESCROW_HEALTH_WARNING = 'EscrowHealthWarning';
const TOKEN_ANOMALY_BREAKER_TRIPPED = 'TokenAnomalyBreakerTripped';

function createEscrowHealthAlert({
  webhookUrl = process.env.ESCROW_HEALTH_ALERT_WEBHOOK_URL,
  fetchImpl = globalThis.fetch,
  logger = console.error
} = {}) {
  return async function alertEscrowHealthWarning(event) {
    const alert = {
      event: ESCROW_HEALTH_WARNING,
      warning_code: event.warning_type,
      invoice_id: event.invoice_id
    };

    logger('Escrow health warning', alert);

    if (!webhookUrl) return;
    if (typeof fetchImpl !== 'function') {
      throw new Error('Webhook delivery requires a Node.js runtime with fetch support');
    }

    const response = await fetchImpl(webhookUrl, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(alert)
    });

    if (!response.ok) {
      throw new Error(`Health alert webhook returned HTTP ${response.status}`);
    }
  };
}

function createTokenAnomalyBreakerAlert({
  webhookUrl = process.env.TOKEN_ANOMALY_BREAKER_WEBHOOK_URL,
  fetchImpl = globalThis.fetch,
  logger = console.error
} = {}) {
  return async function alertTokenAnomalyBreakerTripped(event) {
    const alert = {
      event: TOKEN_ANOMALY_BREAKER_TRIPPED,
      invoice_id: event.invoice_id,
      token: event.token,
      error_code: event.error_code,
      anomaly_count: event.anomaly_count,
      threshold: event.threshold,
      tripped_at_ledger: event.tripped_at_ledger
    };

    logger('Token anomaly breaker tripped', alert);

    if (!webhookUrl) return;
    if (typeof fetchImpl !== 'function') {
      throw new Error('Webhook delivery requires a Node.js runtime with fetch support');
    }

    const response = await fetchImpl(webhookUrl, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(alert)
    });

    if (!response.ok) {
      throw new Error(`Anomaly breaker webhook returned HTTP ${response.status}`);
    }
  };
}

module.exports = { 
  createEscrowHealthAlert,
  createTokenAnomalyBreakerAlert
};
