# Backend REST API reference

This reference documents all 28 HTTP endpoints exposed by the Node.js backend:
1 health route, 9 vesting routes, 9 token routes, and 9 multisig routes. The
request and response shapes below describe the API as implemented in
`backend/src/routes/`.

## Base URL and examples

Start the backend with `cd backend && npm start`. Unless the server is configured
differently, the API listens on port 3001:

```bash
API_BASE=http://localhost:3001/api
```

The curl examples below also use these placeholders:

```bash
VESTING_ID="CVESTINGCONTRACTID000000000000000000000000000000000000000"
TOKEN_ID="CTOKENCONTRACTID00000000000000000000000000000000000000000"
MULTISIG_ID="CMULTISIGCONTRACTID00000000000000000000000000000000000"
ADMIN="GADMINACCOUNTADDRESS00000000000000000000000000000000"
BENEFICIARY="GBENEFICIARYACCOUNTADDRESS000000000000000000000000"
SPENDER="GSPENDERACCOUNTADDRESS0000000000000000000000000000000"
```

## Common conventions

- All request and response bodies are JSON.
- Every route except `GET /api/health` requires a contract ID:
  - GET requests accept it as the `contractId` query parameter.
  - POST requests accept it as the `contractId` body field.
  - If the query/body value is absent, the backend uses the corresponding
    environment variable: `VESTING_CONTRACT_ID`, `TOKEN_CONTRACT_ID`, or
    `MULTISIG_CONTRACT_ID`.
  - If no value is available, the route returns HTTP 400 with
    `{"error":"contractId is required"}`.
- Read endpoints return HTTP 200 with this envelope:

  ```json
  {
    "success": true,
    "data": {}
  }
  ```

- Mutating endpoints are stubs that return HTTP 202. They do not sign or submit
  a Stellar transaction; they acknowledge that a transaction request has been
  accepted for preparation and echo the request data:

  ```json
  {
    "success": true,
    "message": "Transaction ready.",
    "data": {}
  }
  ```

- Route-level validation failures return HTTP 400 with
  `{"error":"<human-readable reason>"}`.
- Unknown paths return HTTP 404 with `{"error":"Not found"}`.
- More than 120 requests per minute from one client receive HTTP 429 with
  `{"error":"Too many requests, please slow down."}`.
- Unexpected failures return HTTP 500 with
  `{"error":"<message>","code":"INTERNAL_ERROR"}`.
- JSON request bodies are limited to 1 MB.

## Health

### GET /api/health

Returns the backend process status and its configured Stellar network.

Request: none.

Success response, HTTP 200:

```json
{
  "status": "ok",
  "timestamp": "2026-01-01T00:00:00.000Z",
  "network": "testnet",
  "rpc": "https://soroban-testnet.stellar.org"
}
```

Errors: HTTP 500 if the route cannot build its response.

```bash
curl -sS "$API_BASE/health"
```

## Vesting routes

### GET /api/vesting/schedule/:id

Returns the stub representation of one vesting schedule.

Request:

| Location | Field | Type | Required |
|----------|-------|------|----------|
| Path | `id` | Integer schedule ID | Yes |
| Query | `contractId` | Contract ID string | Yes, unless `VESTING_CONTRACT_ID` is set |

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "CVESTING...",
    "note": "Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data."
  }
}
```

Errors: HTTP 400 when no contract ID is available; HTTP 500 when the path ID is
not a valid integer.

```bash
curl -sS "$API_BASE/vesting/schedule/1?contractId=$VESTING_ID"
```

### GET /api/vesting/claimable/:id

Returns the stub claimable amount for one schedule.

Request:

| Location | Field | Type | Required |
|----------|-------|------|----------|
| Path | `id` | Integer schedule ID | Yes |
| Query | `contractId` | Contract ID string | Yes, unless `VESTING_CONTRACT_ID` is set |

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "scheduleId": 1,
    "claimableAmount": 0,
    "note": "Set VESTING_CONTRACT_ID to query live contract."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/vesting/claimable/1?contractId=$VESTING_ID"
```

### POST /api/vesting/schedule

Accepts a request to create a vesting schedule.

Request body:

| Field | Type | Required | Notes |
|-------|------|----------|-------|
| `contractId` | String | Yes, unless `VESTING_CONTRACT_ID` is set | Vesting contract ID |
| `from` | Stellar address string | Yes | Token holder supplying the deposit |
| `beneficiary` | Stellar address string | Yes | Schedule beneficiary |
| `tokenAddress` | Contract ID string | Yes | Token contract used by the schedule |
| `totalAmount` | Integer or numeric string | Yes | Must be greater than zero |
| `startTime` | Integer Unix timestamp | No | Defaults to the current Unix time |
| `cliffDuration` | Integer seconds | No | Defaults to zero |
| `totalDuration` | Integer seconds | Yes for a usable schedule | Stub validation checks presence only |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Schedule creation queued. Sign and submit the transaction.",
  "data": {
    "contractId": "CVESTING...",
    "from": "GADMIN...",
    "beneficiary": "GBENEFICIARY...",
    "tokenAddress": "CTOKEN...",
    "totalAmount": 1000,
    "startTime": 1767225600,
    "cliffDuration": 0,
    "totalDuration": 31536000
  }
}
```

Errors: HTTP 400 when the contract ID, `from`, `beneficiary`, `tokenAddress`,
or `totalAmount` is missing; when `totalAmount` is not positive; or when
`cliffDuration` exceeds `totalDuration`.

```bash
curl -sS -X POST "$API_BASE/vesting/schedule" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$VESTING_ID"'",
    "from": "'"$ADMIN"'",
    "beneficiary": "'"$BENEFICIARY"'",
    "tokenAddress": "'"$TOKEN_ID"'",
    "totalAmount": 1000,
    "startTime": 1767225600,
    "cliffDuration": 2592000,
    "totalDuration": 31536000
  }'
```

### POST /api/vesting/claim

Accepts a request to claim vested tokens for one schedule.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `VESTING_CONTRACT_ID` is set |
| `scheduleId` | Integer | Yes |
| `beneficiary` | Stellar address string | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Claim transaction ready for signing.",
  "data": {
    "scheduleId": 1,
    "beneficiary": "GBENEFICIARY...",
    "contractId": "CVESTING..."
  }
}
```

Errors: HTTP 400 when the contract ID, `scheduleId`, or `beneficiary` is
missing.

```bash
curl -sS -X POST "$API_BASE/vesting/claim" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$VESTING_ID"'",
    "scheduleId": 1,
    "beneficiary": "'"$BENEFICIARY"'"
  }'
```

### POST /api/vesting/revoke

Accepts an administrative request to revoke a schedule and return unvested
tokens.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `VESTING_CONTRACT_ID` is set |
| `scheduleId` | Integer | Yes |
| `recipient` | Stellar address string | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Revoke transaction ready for signing.",
  "data": {
    "scheduleId": 1,
    "recipient": "GADMIN...",
    "contractId": "CVESTING..."
  }
}
```

Errors: HTTP 400 when the contract ID, `scheduleId`, or `recipient` is missing.

```bash
curl -sS -X POST "$API_BASE/vesting/revoke" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$VESTING_ID"'",
    "scheduleId": 1,
    "recipient": "'"$ADMIN"'"
  }'
```

### POST /api/vesting/pause

Accepts an administrative request to pause the vesting contract.

Request body: `contractId`, required as described in the common conventions.

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Pause transaction ready."
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS -X POST "$API_BASE/vesting/pause" \
  -H 'Content-Type: application/json' \
  -d '{"contractId": "'"$VESTING_ID"'"}'
```

### POST /api/vesting/unpause

Accepts an administrative request to unpause the vesting contract.

Request body: `contractId`, required as described in the common conventions.

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Unpause transaction ready."
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS -X POST "$API_BASE/vesting/unpause" \
  -H 'Content-Type: application/json' \
  -d '{"contractId": "'"$VESTING_ID"'"}'
```

### GET /api/vesting/beneficiary/:addr

Returns the stub list of schedule IDs for one beneficiary.

Request:

| Location | Field | Type | Required |
|----------|-------|------|----------|
| Path | `addr` | Stellar address string | Yes |
| Query | `contractId` | Contract ID string | Yes, unless `VESTING_CONTRACT_ID` is set |

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "beneficiary": "GBENEFICIARY...",
    "scheduleIds": [],
    "contractId": "CVESTING..."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/vesting/beneficiary/$BENEFICIARY?contractId=$VESTING_ID"
```

### GET /api/vesting/count

Returns the stub total number of vesting schedules.

Request: `contractId` query parameter, required unless
`VESTING_CONTRACT_ID` is set.

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "count": 0,
    "contractId": "CVESTING..."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/vesting/count?contractId=$VESTING_ID"
```

## Token routes

### GET /api/token/info

Returns stub token metadata and total supply.

Request: `contractId` query parameter, required unless `TOKEN_CONTRACT_ID` is
set.

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "contractId": "CTOKEN...",
    "name": "Vesting Token",
    "symbol": "VEST",
    "decimals": 7,
    "totalSupply": 0,
    "note": "Set TOKEN_CONTRACT_ID to read live data."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/token/info?contractId=$TOKEN_ID"
```

### GET /api/token/balance/:addr

Returns the stub token balance for one address.

Request:

| Location | Field | Type | Required |
|----------|-------|------|----------|
| Path | `addr` | Stellar address string | Yes |
| Query | `contractId` | Contract ID string | Yes, unless `TOKEN_CONTRACT_ID` is set |

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "address": "GBENEFICIARY...",
    "balance": 0,
    "contractId": "CTOKEN..."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/token/balance/$BENEFICIARY?contractId=$TOKEN_ID"
```

### GET /api/token/allowance

Returns the stub allowance granted by one address to a spender.

Query parameters:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | Contract ID string | Yes, unless `TOKEN_CONTRACT_ID` is set |
| `owner` | Stellar address string | Yes |
| `spender` | Stellar address string | Yes |

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "owner": "GADMIN...",
    "spender": "GSPENDER...",
    "allowance": 0,
    "contractId": "CTOKEN..."
  }
}
```

Errors: HTTP 400 when the contract ID, `owner`, or `spender` is missing.

```bash
curl -sS "$API_BASE/token/allowance?contractId=$TOKEN_ID&owner=$ADMIN&spender=$SPENDER"
```

### POST /api/token/mint

Accepts an administrative request to mint tokens.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `TOKEN_CONTRACT_ID` is set |
| `to` | Stellar address string | Yes |
| `amount` | Integer or numeric string | Yes; must be positive |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Mint transaction ready.",
  "data": {
    "to": "GBENEFICIARY...",
    "amount": 1000,
    "contractId": "CTOKEN..."
  }
}
```

Errors: HTTP 400 when the contract ID or `to` is missing, when `amount` is
missing, or when `amount` is zero or negative.

```bash
curl -sS -X POST "$API_BASE/token/mint" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$TOKEN_ID"'",
    "to": "'"$BENEFICIARY"'",
    "amount": 1000
  }'
```

### POST /api/token/burn

Accepts a request to burn tokens held by an address.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `TOKEN_CONTRACT_ID` is set |
| `from` | Stellar address string | Yes |
| `amount` | Positive integer or numeric string | Yes; a valid burn uses a positive amount |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Burn transaction ready.",
  "data": {
    "from": "GADMIN...",
    "amount": 100,
    "contractId": "CTOKEN..."
  }
}
```

Errors: HTTP 400 when the contract ID, `from`, or `amount` is missing. The stub
does not separately reject a non-positive amount; the token contract itself does
when the transaction is prepared and submitted.

```bash
curl -sS -X POST "$API_BASE/token/burn" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$TOKEN_ID"'",
    "from": "'"$ADMIN"'",
    "amount": 100
  }'
```

### POST /api/token/transfer

Accepts a request to transfer tokens between two addresses.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `TOKEN_CONTRACT_ID` is set |
| `from` | Stellar address string | Yes |
| `to` | Stellar address string | Yes |
| `amount` | Positive integer or numeric string | Yes; a valid transfer uses a positive amount |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Transfer transaction ready.",
  "data": {
    "from": "GADMIN...",
    "to": "GBENEFICIARY...",
    "amount": 250,
    "contractId": "CTOKEN..."
  }
}
```

Errors: HTTP 400 when the contract ID, `from`, `to`, or `amount` is missing.
The stub does not separately reject a non-positive amount; the token contract
itself does when the transaction is prepared and submitted.

```bash
curl -sS -X POST "$API_BASE/token/transfer" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$TOKEN_ID"'",
    "from": "'"$ADMIN"'",
    "to": "'"$BENEFICIARY"'",
    "amount": 250
  }'
```

### POST /api/token/approve

Accepts a request to grant a spender an allowance.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `TOKEN_CONTRACT_ID` is set |
| `owner` | Stellar address string | Yes |
| `spender` | Stellar address string | Yes |
| `amount` | Integer or numeric string | Yes; zero is valid and revokes the allowance |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Approve transaction ready.",
  "data": {
    "owner": "GADMIN...",
    "spender": "GSPENDER...",
    "amount": 500,
    "contractId": "CTOKEN..."
  }
}
```

Errors: HTTP 400 when the contract ID, `owner`, `spender`, or `amount` is
missing.

```bash
curl -sS -X POST "$API_BASE/token/approve" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$TOKEN_ID"'",
    "owner": "'"$ADMIN"'",
    "spender": "'"$SPENDER"'",
    "amount": 500
  }'
```

### POST /api/token/pause

Accepts an administrative request to pause the token contract.

Request body: `contractId`, required as described in the common conventions.

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Pause transaction ready."
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS -X POST "$API_BASE/token/pause" \
  -H 'Content-Type: application/json' \
  -d '{"contractId": "'"$TOKEN_ID"'"}'
```

### POST /api/token/unpause

Accepts an administrative request to unpause the token contract.

Request body: `contractId`, required as described in the common conventions.

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Unpause transaction ready."
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS -X POST "$API_BASE/token/unpause" \
  -H 'Content-Type: application/json' \
  -d '{"contractId": "'"$TOKEN_ID"'"}'
```

## Multisig routes

### POST /api/multisig/proposal

Accepts a request to submit a multisig proposal.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `MULTISIG_CONTRACT_ID` is set |
| `proposer` | Stellar address string | Yes |
| `description` | String | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Proposal transaction ready for signing.",
  "data": {
    "proposer": "GADMIN...",
    "description": "Pause the vesting contract",
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when the contract ID, `proposer`, or `description` is missing.

```bash
curl -sS -X POST "$API_BASE/multisig/proposal" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$MULTISIG_ID"'",
    "proposer": "'"$ADMIN"'",
    "description": "Pause the vesting contract"
  }'
```

### GET /api/multisig/proposal/:id

Returns the stub representation of one multisig proposal.

Request:

| Location | Field | Type | Required |
|----------|-------|------|----------|
| Path | `id` | Integer proposal ID | Yes |
| Query | `contractId` | Contract ID string | Yes, unless `MULTISIG_CONTRACT_ID` is set |

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "id": 1,
    "contractId": "CMULTISIG...",
    "note": "Set MULTISIG_CONTRACT_ID to read live data."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/multisig/proposal/1?contractId=$MULTISIG_ID"
```

### POST /api/multisig/confirm

Accepts a request for one owner to confirm a proposal.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `MULTISIG_CONTRACT_ID` is set |
| `owner` | Stellar address string | Yes |
| `proposalId` | Integer | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Confirm transaction ready.",
  "data": {
    "owner": "GADMIN...",
    "proposalId": 1,
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when the contract ID, `owner`, or `proposalId` is missing.

```bash
curl -sS -X POST "$API_BASE/multisig/confirm" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$MULTISIG_ID"'",
    "owner": "'"$ADMIN"'",
    "proposalId": 1
  }'
```

### POST /api/multisig/revoke-confirm

Accepts a request for one owner to revoke a proposal confirmation.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `MULTISIG_CONTRACT_ID` is set |
| `owner` | Stellar address string | Yes |
| `proposalId` | Integer | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Revoke confirmation transaction ready.",
  "data": {
    "owner": "GADMIN...",
    "proposalId": 1,
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when the contract ID, `owner`, or `proposalId` is missing.

```bash
curl -sS -X POST "$API_BASE/multisig/revoke-confirm" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$MULTISIG_ID"'",
    "owner": "'"$ADMIN"'",
    "proposalId": 1
  }'
```

### POST /api/multisig/execute

Accepts a request to execute a proposal once its confirmation threshold has
been reached.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `MULTISIG_CONTRACT_ID` is set |
| `proposalId` | Integer | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Execute transaction ready.",
  "data": {
    "proposalId": 1,
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when the contract ID or `proposalId` is missing.

```bash
curl -sS -X POST "$API_BASE/multisig/execute" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$MULTISIG_ID"'",
    "proposalId": 1
  }'
```

### POST /api/multisig/cancel

Accepts a request to cancel a proposal.

Request body:

| Field | Type | Required |
|-------|------|----------|
| `contractId` | String | Yes, unless `MULTISIG_CONTRACT_ID` is set |
| `caller` | Stellar address string | Yes |
| `proposalId` | Integer | Yes |

Success response, HTTP 202:

```json
{
  "success": true,
  "message": "Cancel transaction ready.",
  "data": {
    "caller": "GADMIN...",
    "proposalId": 1,
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when the contract ID, `caller`, or `proposalId` is missing.

```bash
curl -sS -X POST "$API_BASE/multisig/cancel" \
  -H 'Content-Type: application/json' \
  -d '{
    "contractId": "'"$MULTISIG_ID"'",
    "caller": "'"$ADMIN"'",
    "proposalId": 1
  }'
```

### GET /api/multisig/owners

Returns the stub list of multisig owner addresses.

Request: `contractId` query parameter, required unless
`MULTISIG_CONTRACT_ID` is set.

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "owners": [],
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/multisig/owners?contractId=$MULTISIG_ID"
```

### GET /api/multisig/threshold

Returns the stub multisig confirmation threshold.

Request: `contractId` query parameter, required unless
`MULTISIG_CONTRACT_ID` is set.

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "threshold": 0,
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/multisig/threshold?contractId=$MULTISIG_ID"
```

### GET /api/multisig/count

Returns the stub total number of multisig proposals.

Request: `contractId` query parameter, required unless
`MULTISIG_CONTRACT_ID` is set.

Success response, HTTP 200:

```json
{
  "success": true,
  "data": {
    "count": 0,
    "contractId": "CMULTISIG..."
  }
}
```

Errors: HTTP 400 when no contract ID is available.

```bash
curl -sS "$API_BASE/multisig/count?contractId=$MULTISIG_ID"
```
