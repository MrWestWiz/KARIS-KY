# Clone Lineage Tracking — Operator Quick Reference

## What Changed?

Cloned escrows now include an **immutable lineage record** tracking:
- Which template they were cloned from
- When they were cloned (ledger timestamp & sequence)
- Their position in the clone tree

## For Operators

### Reading Clone Lineage

**On-Chain Read:**
```bash
# Using soroban CLI or SDK
contract_id=<clone_contract_address>
soroban contract invoke \
  --id $contract_id \
  --fn get_clone_lineage \
  -- 
```

**Response (if clone):**
```json
{
  "template_contract": "CBQHQ.../abc123=",
  "clone_ledger_index": 1,
  "cloned_at_ledger_timestamp": 1703107200,
  "cloned_at_ledger_sequence": 48392510
}
```

**Response (if init-created):**
```json
null
```

### Cloning a Template

**Existing behavior — unchanged:**
```bash
soroban contract invoke \
  --id $clone_target_id \
  --fn clone_settled_escrow \
  --arg $template_contract_address \
  --arg '"NEW_INVOICE_ID"' \
  --arg 500000 \
  --
```

**New validation — template must be:**
1. ✅ In **settled** state (status = 2)
2. ✅ **Not paused** (administrative pause not active)
3. ✅ **Not archived** (status ≠ 5)

If any condition fails → `CloneNotSettled` error (216).

### Checking If Cloning Is Allowed

**Before attempting clone:**
```bash
# 1. Check template status
template_status=$(soroban contract invoke \
  --id $template_id \
  --fn get_escrow \
  -- | jq '.status')

if [ "$template_status" -ne 2 ]; then
  echo "ERROR: Template not settled (status=$template_status)"
  exit 1
fi

# 2. Check if template is paused
is_paused=$(soroban contract invoke \
  --id $template_id \
  --fn is_escrow_paused \
  --)

if [ "$is_paused" = "true" ]; then
  echo "ERROR: Template is paused; cannot clone"
  exit 1
fi

# 3. If checks pass, proceed with clone
echo "Template ready for cloning"
```

## For Dashboard/Admin UI

### Rendering Clone Trees

**Step 1: Identify if escrow is a clone**
```typescript
const lineage = await contract.get_clone_lineage();

if (!lineage) {
  console.log("This is an original (init-created) escrow");
} else {
  console.log(`This is a clone of: ${lineage.template_contract}`);
}
```

**Step 2: If clone, render upward to template**
```typescript
async function getTemplateAndSiblings(cloneAddress: string) {
  const lineage = await getCloneLineage(cloneAddress);
  
  if (!lineage) return null;
  
  return {
    templateAddress: lineage.template_contract,
    clonePosition: lineage.clone_ledger_index,
    clonedAtTimestamp: lineage.cloned_at_ledger_timestamp,
  };
}
```

**Step 3: Find all clones of a template**
```typescript
// Query EscrowCloned events with template_contract as topic
const cloneEvents = await queryEvents({
  contract: registryContractId,
  event: "EscrowCloned",
  topics: { template_contract: templateAddress },
});

// Build clone tree
const tree = {
  root: templateAddress,
  clones: cloneEvents.map(evt => ({
    address: evt.new_escrow_id,
    invoiceId: evt.new_invoice_id,
    clonedAt: evt.cloned_at_ledger_timestamp,
    admin: evt.admin,
  })),
};
```

### Admin Dashboard Display

**Clone Tree View:**
```
📄 Template: CBQHQ...abc123=
   Status: Settled ✓
   Paused: No ✓
   Created: 2024-12-20T16:00:00Z
   
   📋 Clones (3):
     1. NEW_INV_001 (CBXYZ...def456=)
        └─ Position: 1, Created: 2024-12-20T17:30:00Z
     
     2. NEW_INV_002 (CBMNO...ghi789=)
        └─ Position: 2, Created: 2024-12-20T18:45:00Z
     
     3. NEW_INV_003 (CBPQR...jkl012=)
        └─ Position: 3, Created: 2024-12-20T19:20:00Z
```

## Troubleshooting

### "Clone failed with error 216: CloneNotSettled"

**Likely causes:**
1. Template not settled → check `get_escrow().status` (must be 2)
2. Template is paused → check `is_escrow_paused()` (must be false)
3. Template is archived → check `get_escrow().status` (must not be 5)

**Solution:**
- If paused: admin must call `set_escrow_paused(false)` to resume
- If not settled: template must reach settlement first
- If archived: cannot clone; use different template

### "I can't find my clone's lineage"

**Likely causes:**
1. Escrow was created via `init`, not `clone_settled_escrow` → lineage is `None`
2. Looking at wrong contract address

**Solution:**
- Verify contract address matches clone instance
- Check if `get_clone_lineage()` returns `null` (normal for init-created escrows)

### "Lineage looks incorrect after clone"

**Lineage is immutable — cannot change.**
- Once written at clone time, lineage cannot be modified
- Timestamps and indices are locked in storage
- This is by design (audit trail)

## Best Practices

1. **Always read lineage before dashboard display** → shows clone relationship clearly
2. **Archive templates when done** → prevents accidental cloning from old escrows
3. **Document clone trees** → helps audit which templates produced live escrows
4. **Monitor clone events** → use `EscrowCloned` events for lineage reconstruction
5. **Use paused status during maintenance** → temporarily block cloning without archiving

## Event Fields (For Indexers)

The `EscrowCloned` event now includes:

```json
{
  "name": "escrow_cl",
  "template_invoice_id": "TEMPLATE_ID",
  "new_invoice_id": "NEW_ID",
  "admin": "G...",
  "sme_address": "G...",
  "yield_bps": 800,
  "maturity": 1234567890,
  "new_amount": "500000",
  
  "template_contract": "CBQHQ...",           // ← NEW
  "clone_ledger_index": 1,                    // ← NEW
  "cloned_at_ledger_timestamp": 1703107200   // ← NEW
}
```

Use these fields to:
- Reconstruct clone trees from events
- Audit cloning patterns
- Link clones to templates
- Track when clones were created

---

## Quick Comparison: Before vs. After

| Aspect | Before | After |
|--------|--------|-------|
| Clone lineage readable | Via event scraping only | Direct `get_clone_lineage()` call |
| Template tracking | No on-chain record | Stored in clone instance |
| Indexer requirement | Must scan all events | Direct storage read + events |
| Audit trail | Event-based | Storage + events |
| Admin dashboard | Requires event replay | Instant lineage lookup |
| Clone tree rendering | Complex off-chain logic | Simple on-chain graph |

---

## See Also

- **Implementation Details:** `LINEAGE_TRACKING_IMPLEMENTATION.md`
- **Clone Operator Guide:** `CLONE_OPERATOR_GUIDE.md`
- **Contract API:** `contract.rs` → `get_clone_lineage()` rustdoc

