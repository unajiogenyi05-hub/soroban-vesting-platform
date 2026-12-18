# Soroban Vesting Platform — API Reference

Base URL: `http://localhost:3001`

All responses are JSON.  Successful responses have the shape:

```json
{ "success": true, "data": { ... } }
```

Error responses have the shape:

```json
{ "error": "human-readable message", "code": "ERROR_CODE" }
```

---

## Health

### GET /api/health

Returns server status.

**Response 200**
```json
{
  "success": true,
  "data": { "status": "ok", "timestamp": "2024-01-01T00:00:00.000Z" }
}
```

---

## Vesting routes

All vesting routes require a `contractId`.  It is resolved in this order:

1. `contractId` in the request body (mutating routes) or query string (read routes).
2. `VESTING_CONTRACT_ID` environment variable.

If none is set, the route returns `400 contractId is required`.

### Live vs stub behaviour

When both `VESTING_CONTRACT_ID` and `SOURCE_SECRET_KEY` are set, read-only routes
simulate the corresponding contract function and return mapped live data.  When
either is absent they return a documented stub (zeroed amounts, `status: "Active"`,
and a `.note` field) with the same key set so clients written against the
documented types parse both branches without conditionals.

---

### POST /api/vesting/schedule

Create a vesting schedule.

**Request body**
| Field | Type | Required | Notes |
|---|---|---|---|
| contractId | string | no | Falls back to env |
| from | string | yes | Funder Stellar address |
| beneficiary | string | yes | Recipient Stellar address |
| tokenAddress | string | yes | SEP-0041 token contract ID |
| totalAmount | number\|string | yes | Must be positive |
| startTime | number | no | Unix timestamp; defaults to now |
| cliffDuration | number | no | Seconds; must not exceed totalDuration |
| totalDuration | number | yes | Seconds; must be positive |

**Response 202**
```json
{
  "success": true,
  "message": "Schedule creation queued. Sign and submit the transaction.",
  "data": {
    "contractId": "C...",
    "from": "G...",
    "beneficiary": "G...",
    "tokenAddress": "C...",
    "totalAmount": 1000000,
    "startTime": 1700000000,
    "cliffDuration": 2592000,
    "totalDuration": 31536000
  }
}
```

**Errors**
| Status | Message |
|---|---|
| 400 | `Missing required fields` |
| 400 | `totalAmount must be positive` |
| 400 | `cliffDuration cannot exceed totalDuration` |
| 400 | `contractId is required` |

---

### GET /api/vesting/schedule/:id

Return full schedule data for a schedule ID.

**Path param**: `id` — positive integer schedule ID.

**Response 200** (stub — no live config)
```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "C...",
    "beneficiary": null,
    "token": null,
    "totalAmount": "0",
    "claimedAmount": "0",
    "startTime": 0,
    "cliffDuration": 0,
    "totalDuration": 0,
    "status": "Active",
    "note": "Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data."
  }
}
```

**Response 200** (live — both env vars set)
```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "C...",
    "beneficiary": "G...",
    "token": "C...",
    "totalAmount": "1000000000",
    "claimedAmount": "250000000",
    "startTime": 1700000000,
    "cliffDuration": 2592000,
    "totalDuration": 31536000,
    "status": "Active"
  }
}
```

Amount fields are always strings.  `status` is one of `Active`, `Completed`, `Revoked`.

---

### GET /api/vesting/claimable/:id

Return the currently claimable (vested but unclaimed) amount for a schedule.

**Path param**: `id` — positive integer schedule ID.

**Response 200**
```json
{
  "success": true,
  "data": {
    "scheduleId": 1,
    "claimableAmount": "0",
    "note": "Set VESTING_CONTRACT_ID to query live contract."
  }
}
```

---

### GET /api/vesting/progress/:id

Return a full progress snapshot for a schedule: total, claimed, vested,
claimable and unvested amounts, plus status.  All amounts are strings.

Maps to the contract's `get_vesting_progress` read-only view (no TTL bump).

**Path param**: `id` — positive integer schedule ID.

**Response 200** (stub)
```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "C...",
    "totalAmount": "0",
    "claimed": "0",
    "vested": "0",
    "claimable": "0",
    "unvested": "0",
    "status": "Active",
    "note": "Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data."
  }
}
```

**Response 200** (live)
```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "C...",
    "totalAmount": "1000000000",
    "claimed": "250000000",
    "vested": "400000000",
    "claimable": "150000000",
    "unvested": "600000000",
    "status": "Active"
  }
}
```

**Errors**
| Status | Message |
|---|---|
| 400 | `scheduleId must be a positive integer` — id is non-numeric, zero or negative |
| 400 | `contractId is required` |

---

### GET /api/vesting/unvested/:id

Return the still-unvested token amount for a schedule.  Amount is a string.

Maps to the contract's `get_unvested_amount` read-only view (no TTL bump).

**Path param**: `id` — positive integer schedule ID.

**Response 200** (stub)
```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "C...",
    "unvested": "0",
    "note": "Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data."
  }
}
```

**Response 200** (live)
```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "C...",
    "unvested": "600000000"
  }
}
```

**Errors**
| Status | Message |
|---|---|
| 400 | `scheduleId must be a positive integer` — id is non-numeric, zero or negative |
| 400 | `contractId is required` |

---

### GET /api/vesting/schedules

Return a paginated list of schedule summaries.

Maps to the contract's `get_schedules_paginated` read-only view (no TTL bump).

The default limit is **50**.  This bound protects the JSON payload size; the
contract's own view does the same.  Clients must pass explicit `offset` and
`limit` to page through results.

**Query params**
| Param | Type | Default | Notes |
|---|---|---|---|
| offset | integer | 0 | Non-negative; starting schedule index |
| limit | integer | 50 | Positive; must not exceed 50 |
| contractId | string | — | Falls back to env |

**Response 200** (stub)
```json
{
  "success": true,
  "data": {
    "contractId": "C...",
    "offset": 0,
    "limit": 50,
    "items": [],
    "note": "Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data."
  }
}
```

**Response 200** (live)
```json
{
  "success": true,
  "data": {
    "contractId": "C...",
    "offset": 0,
    "limit": 2,
    "items": [
      {
        "id": 0,
        "beneficiary": "G...",
        "token": "C...",
        "totalAmount": "1000000000",
        "claimedAmount": "0",
        "startTime": 1700000000,
        "cliffDuration": 2592000,
        "totalDuration": 31536000,
        "status": "Active"
      },
      {
        "id": 1,
        "beneficiary": "G...",
        "token": "C...",
        "totalAmount": "500000000",
        "claimedAmount": "250000000",
        "startTime": 1700000000,
        "cliffDuration": 0,
        "totalDuration": 15768000,
        "status": "Active"
      }
    ]
  }
}
```

**Errors**
| Status | Message |
|---|---|
| 400 | `offset: must be a non-negative integer` |
| 400 | `limit: must be a non-negative integer` |
| 400 | `limit must be a positive integer` — limit is zero |
| 400 | `limit must not exceed 50` — limit exceeds 50 |
| 400 | `contractId is required` |

---

### POST /api/vesting/claim

Prepare a claim transaction.

**Request body**
| Field | Type | Required | Notes |
|---|---|---|---|
| contractId | string | no | Falls back to env |
| scheduleId | number | yes | Must be a positive integer |
| beneficiary | string | yes | Claimant address |
| sourceAccount | string | no | Public key; when present and live config exists, `unsignedTransactionXdr` is returned |

**Response 202**
```json
{
  "success": true,
  "message": "Claim transaction ready for signing.",
  "data": {
    "scheduleId": 1,
    "beneficiary": "G...",
    "contractId": "C..."
  }
}
```

**Errors**
| Status | Message |
|---|---|
| 400 | `scheduleId and beneficiary are required` |
| 400 | `scheduleId must be a positive integer` — scheduleId is non-numeric, zero or negative |
| 400 | `contractId is required` |

---

### POST /api/vesting/revoke

Prepare a revoke transaction (admin only).

**Request body**
| Field | Type | Required | Notes |
|---|---|---|---|
| contractId | string | no | Falls back to env |
| scheduleId | number | yes | Must be a positive integer |
| recipient | string | yes | Address to receive unvested tokens |

**Response 202**
```json
{
  "success": true,
  "message": "Revoke transaction ready for signing.",
  "data": {
    "scheduleId": 1,
    "recipient": "G...",
    "contractId": "C..."
  }
}
```

**Errors**
| Status | Message |
|---|---|
| 400 | `scheduleId and recipient are required` |
| 400 | `scheduleId must be a positive integer` — scheduleId is non-numeric, zero or negative |
| 400 | `contractId is required` |

---

### POST /api/vesting/pause

Pause the contract (admin only).  Returns 202 with a stub message.

---

### POST /api/vesting/unpause

Unpause the contract (admin only).  Returns 202 with a stub message.

---

### GET /api/vesting/beneficiary/:addr

List schedule IDs for a beneficiary address.

**Response 200**
```json
{
  "success": true,
  "data": {
    "beneficiary": "G...",
    "scheduleIds": [],
    "contractId": "C..."
  }
}
```

---

### GET /api/vesting/count

Return the total number of schedules.

**Response 200**
```json
{
  "success": true,
  "data": { "count": 0, "contractId": "C..." }
}
```

---

## Token routes

All token routes require a `contractId` (from request or `TOKEN_CONTRACT_ID` env).

### GET /api/token/info

**Response 200**
```json
{
  "success": true,
  "data": {
    "contractId": "C...",
    "name": "Vesting Token",
    "symbol": "VEST",
    "decimals": 7,
    "totalSupply": 0
  }
}
```

### GET /api/token/balance/:addr

**Response 200**
```json
{ "success": true, "data": { "address": "G...", "balance": 0 } }
```

### GET /api/token/allowance

Query params: `owner`, `spender` (both required).

### POST /api/token/mint

Body: `{ to, amount }`.  `amount` must be a positive number or numeric string.

**Errors**
| Status | Message |
|---|---|
| 400 | `to and amount required` |
| 400 | `amount must be positive` |

### POST /api/token/burn

Body: `{ from, amount }`.  `amount` must be positive.

**Errors**
| Status | Message |
|---|---|
| 400 | `from and amount required` |
| 400 | `amount must be positive` |

### POST /api/token/transfer

Body: `{ from, to, amount }`.  `amount` must be strictly positive (zero is rejected).

**Errors**
| Status | Message |
|---|---|
| 400 | `from, to and amount required` |
| 400 | `amount must be positive` |

### POST /api/token/approve

Body: `{ owner, spender, amount }`.  `amount` must be non-negative (zero resets the allowance, matching the contract).

**Errors**
| Status | Message |
|---|---|
| 400 | `owner, spender and amount required` |
| 400 | `amount must be a non-negative number` |

### POST /api/token/pause / POST /api/token/unpause

Returns 202.

---

## Multisig routes

Base: `/api/multisig`.  Routes: `submit`, `confirm`, `revoke`, `execute`,
`cancel`, `owners`, `threshold`.  See source for full request shapes.
