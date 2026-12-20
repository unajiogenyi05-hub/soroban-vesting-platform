'use strict';

const request = require('supertest');

// ── Mock the stellar service ─────────────────────────────────────────────────
// Default: simulateContractCall resolves with a stub i128 value of 42000.
// Individual tests can override via mockResolvedValueOnce.
const mockSimulate = jest.fn().mockResolvedValue({
  result: {
    retval: {
      // scValToNative will be called on this; we mock the module so it returns
      // BigInt(42000) directly.
    },
  },
});

jest.mock('../services/stellar', () => ({
  simulateContractCall: mockSimulate,
  validateStellarAddress: jest.fn((addr) => typeof addr === 'string' && addr.startsWith('G') && !['not-a-stellar-address', 'GABC123'].includes(addr)),
  NETWORK_PASSPHRASE: 'Test SDF Network ; September 2015',
  RPC_URL: 'https://soroban-testnet.stellar.org',
}));

// Mock stellar-sdk so Keypair.fromSecret and scValToNative are controlled.
jest.mock('@stellar/stellar-sdk', () => ({
  Keypair: {
    fromSecret: jest.fn().mockReturnValue({ publicKey: () => 'GPUBKEY' }),
  },
  nativeToScVal: jest.fn().mockReturnValue('mockScVal'),
  scValToNative: jest.fn().mockReturnValue(BigInt(42000)),
  SorobanRpc: { Server: jest.fn() },
  Networks: { TESTNET: 'Test SDF Network ; September 2015', PUBLIC: 'Public Global Stellar Network ; September 2015' },
  TransactionBuilder: jest.fn(),
  BASE_FEE: '100',
  Contract: jest.fn(),
}));

// ── Env setup ─────────────────────────────────────────────────────────────────
// Set TOKEN_CONTRACT_ID so the middleware doesn't return 400.
process.env.TOKEN_CONTRACT_ID = 'CTEST0000000000000000000000000000000000000000000000000000';

const app = require('../index');

// Valid G… Stellar address used in balance tests (56 chars: G + 55 base-32 chars)
const VALID_ADDR = 'GBMOMCDFID6S4ALFZP36ZIVA3RXDEZ6K5IAD5K3IQ3UNYTZHQN4BPMEA';

// Fixtures for the mutation-route tests.  Address validity is decided by the
// mocked validateStellarAddress (see the jest.mock factory above): any string
// starting with 'G' is accepted except the strings listed in its exclusion
// list.  INVALID is one of those excluded strings.
const ADDR_A = 'GABC';
const ADDR_B = 'GDEF';
const INVALID = 'not-a-stellar-address';

describe('Token routes', () => {
  beforeEach(() => {
    jest.clearAllMocks();
    // Re-establish default mock return for each test
    mockSimulate.mockResolvedValue({
      result: { retval: {} },
    });
    const { scValToNative } = require('@stellar/stellar-sdk');
    scValToNative.mockReturnValue(BigInt(42000));
  });

  // ── info ────────────────────────────────────────────────────────────────────

  describe('GET /api/token/info — stub fallback', () => {
    beforeEach(() => { delete process.env.SOURCE_SECRET_KEY; });

    it('returns stub token info when SOURCE_SECRET_KEY is absent', async () => {
      const res = await request(app).get('/api/token/info');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toHaveProperty('symbol');
      expect(res.body.data.name).toBe('Vesting Token');
      expect(res.body.data.symbol).toBe('VEST');
      expect(res.body.data.decimals).toBe(7);
      expect(res.body.data.totalSupply).toBe(0);
      expect(res.body.data).toHaveProperty('note');
      expect(mockSimulate).not.toHaveBeenCalled();
    });
  });

  describe('GET /api/token/info — live call', () => {
    beforeEach(() => {
      process.env.SOURCE_SECRET_KEY = 'SDQFQ4RQMKL7K73TKA3Z6IUXWTUY3XMLHYQH7G4MREIOAG6GZFGIKORJ';
    });
    afterEach(() => { delete process.env.SOURCE_SECRET_KEY; });

    it('calls simulateContractCall four times in parallel and merges results', async () => {
      const { scValToNative } = require('@stellar/stellar-sdk');
      // Four sequential mockReturnValueOnce calls cover name, symbol, decimals, total_supply
      scValToNative
        .mockReturnValueOnce('Live Token')
        .mockReturnValueOnce('LVT')
        .mockReturnValueOnce(BigInt(7))
        .mockReturnValueOnce(BigInt(500000));

      const res = await request(app).get('/api/token/info');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data.name).toBe('Live Token');
      expect(res.body.data.symbol).toBe('LVT');
      expect(res.body.data.decimals).toBe(7);
      expect(res.body.data.totalSupply).toBe('500000');
      expect(res.body.data.contractId).toBe(process.env.TOKEN_CONTRACT_ID);
      expect(res.body.data).not.toHaveProperty('note');
      expect(mockSimulate).toHaveBeenCalledTimes(4);
      expect(mockSimulate).toHaveBeenCalledWith(expect.objectContaining({ method: 'name' }));
      expect(mockSimulate).toHaveBeenCalledWith(expect.objectContaining({ method: 'symbol' }));
      expect(mockSimulate).toHaveBeenCalledWith(expect.objectContaining({ method: 'decimals' }));
      expect(mockSimulate).toHaveBeenCalledWith(expect.objectContaining({ method: 'total_supply' }));
    });

    it('propagates errors from any simulateContractCall to the error handler', async () => {
      mockSimulate.mockRejectedValueOnce(new Error('RPC error'));
      const res = await request(app).get('/api/token/info');
      expect(res.status).toBe(500);
    });

    it('returns token info stub shape with name, symbol, decimals, and totalSupply', async () => {
      const res = await request(app).get('/api/token/info');
      expect(res.status).toBe(200);
      expect(res.body.data).toHaveProperty('name');
      expect(res.body.data).toHaveProperty('symbol');
      expect(res.body.data).toHaveProperty('decimals');
      expect(res.body.data).toHaveProperty('totalSupply');
    });
  });

  // ── balance — stub fallback ─────────────────────────────────────────────────

  describe('GET /api/token/balance/:addr — stub fallback', () => {
    it('returns stub (balance: 0) when SOURCE_SECRET_KEY is not set', async () => {
      delete process.env.SOURCE_SECRET_KEY;
      const res = await request(app).get(`/api/token/balance/${VALID_ADDR}`);
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data.balance).toBe(0);
      expect(mockSimulate).not.toHaveBeenCalled();
    });

    it('returns stub with note field when SOURCE_SECRET_KEY is absent', async () => {
      delete process.env.SOURCE_SECRET_KEY;
      const res = await request(app).get(`/api/token/balance/${VALID_ADDR}`);
      expect(res.body.data).toHaveProperty('note');
    });

    it('returns 200 with data.address and data.balance fields', async () => {
      delete process.env.SOURCE_SECRET_KEY;
      const res = await request(app).get(`/api/token/balance/${VALID_ADDR}`);
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toHaveProperty('address', VALID_ADDR);
      expect(res.body.data).toHaveProperty('balance');
    });
  });

  // ── balance — live simulateContractCall ─────────────────────────────────────

  describe('GET /api/token/balance/:addr — live call', () => {
    beforeEach(() => {
      process.env.SOURCE_SECRET_KEY = 'SDQFQ4RQMKL7K73TKA3Z6IUXWTUY3XMLHYQH7G4MREIOAG6GZFGIKORJ';
    });

    afterEach(() => {
      delete process.env.SOURCE_SECRET_KEY;
    });

    it('calls simulateContractCall and returns parsed balance', async () => {
      const res = await request(app).get(`/api/token/balance/${VALID_ADDR}`);
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      // scValToNative returns BigInt(42000); route converts to string
      expect(res.body.data.balance).toBe('42000');
      expect(mockSimulate).toHaveBeenCalledTimes(1);
      expect(mockSimulate).toHaveBeenCalledWith(
        expect.objectContaining({
          contractId: process.env.TOKEN_CONTRACT_ID,
          method: 'balance',
        })
      );
    });

    it('returns 400 for an invalid Stellar address', async () => {
      const res = await request(app).get('/api/token/balance/not-a-stellar-address');
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
      expect(mockSimulate).not.toHaveBeenCalled();
    });

    it('propagates errors from simulateContractCall to the error handler', async () => {
      mockSimulate.mockRejectedValueOnce(new Error('RPC error'));
      const res = await request(app).get(`/api/token/balance/${VALID_ADDR}`);
      // Error handler returns 500
      expect(res.status).toBe(500);
    });
  });

  // ── allowance ───────────────────────────────────────────────────────────────

  describe('GET /api/token/allowance', () => {
    it('returns 200 with allowance field when owner and spender are provided', async () => {
      const res = await request(app).get(
        '/api/token/allowance?owner=GABC&spender=GDEF'
      );
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toHaveProperty('allowance');
      expect(typeof res.body.data.allowance).toBe('number');
      expect(res.body.data.owner).toBe('GABC');
      expect(res.body.data.spender).toBe('GDEF');
    });

    it('returns 400 when owner param is missing', async () => {
      const res = await request(app).get('/api/token/allowance?spender=GDEF');
      expect(res.status).toBe(400);
      expect(res.body.error).toBeDefined();
    });

    it('returns 400 when spender param is missing', async () => {
      const res = await request(app).get('/api/token/allowance?owner=GABC');
      expect(res.status).toBe(400);
      expect(res.body.error).toBeDefined();
    });

    it('returns 400 when both query params missing', async () => {
      const res = await request(app).get('/api/token/allowance');
      expect(res.status).toBe(400);
    });
  });

  // ── mint ────────────────────────────────────────────────────────────────────

  describe('POST /api/token/mint', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app).post('/api/token/mint').send({ to: ADDR_A, amount: 1000 });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
    });

    it('returns 400 when to or amount missing', async () => {
      const res = await request(app).post('/api/token/mint').send({});
      expect(res.status).toBe(400);
    });

    it('returns 400 when amount is zero or negative', async () => {
      const res = await request(app).post('/api/token/mint').send({ to: ADDR_A, amount: 0 });
      expect(res.status).toBe(400);
    });

    it('returns 400 with descriptive error when to is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/token/mint')
        .send({ to: INVALID, amount: 1000 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/to/i);
    });
  });

  describe('POST /api/token/burn', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/token/burn')
        .send({ from: ADDR_A, amount: 500 });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
    });

    it('returns 400 when fields missing', async () => {
      const res = await request(app).post('/api/token/burn').send({});
      expect(res.status).toBe(400);
    });

    it('returns 400 with descriptive error when from is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/token/burn')
        .send({ from: INVALID, amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/from/i);
    });
  });

  // ── transfer ────────────────────────────────────────────────────────────────

  describe('POST /api/token/transfer', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: ADDR_A, to: ADDR_B, amount: 500 });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
      expect(res.body.message).toBe('Transfer transaction ready.');
      expect(res.body.data).toMatchObject({ from: ADDR_A, to: ADDR_B, amount: 500 });
      expect(res.body.data).toHaveProperty('contractId', process.env.TOKEN_CONTRACT_ID);
    });

    it('returns 400 when from is missing', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ to: ADDR_B, amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/from, to and amount required/);
    });

    it('returns 400 when to is missing', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: ADDR_A, amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/from, to and amount required/);
    });

    it('returns 400 when amount is missing', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: ADDR_A, to: ADDR_B });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/from, to and amount required/);
    });

    it('returns 400 when amount is the empty string', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: ADDR_A, to: ADDR_B, amount: '' });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 with descriptive error when from is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: INVALID, to: ADDR_B, amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/from/i);
    });

    it('returns 400 with descriptive error when to is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: ADDR_A, to: INVALID, amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/to/i);
    });

    it('returns 400 when amount is zero', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: 'GABC', to: 'GDEF', amount: 0 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/amount must be positive/);
    });

    it('returns 400 when amount is negative', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: 'GABC', to: 'GDEF', amount: -5 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/amount must be positive/);
    });

    it('returns 400 when amount is a non-numeric string', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: 'GABC', to: 'GDEF', amount: 'abc' });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 when amount is a boolean', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: 'GABC', to: 'GDEF', amount: true });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 202 when amount is a numeric string', async () => {
      const res = await request(app)
        .post('/api/token/transfer')
        .send({ from: 'GABC', to: 'GDEF', amount: '100' });
      expect(res.status).toBe(202);
      expect(res.body.data).toMatchObject({ amount: '100' });
    });
  });

  // ── approve ─────────────────────────────────────────────────────────────────

  describe('POST /api/token/approve', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: ADDR_A, spender: ADDR_B, amount: 1000 });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toMatchObject({ owner: 'GABC', spender: 'GDEF', amount: 1000 });
    });

    it('returns 400 when fields missing', async () => {
      const res = await request(app).post('/api/token/approve').send({});
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 when owner is missing', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ spender: 'GDEF', amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 when spender is missing', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: 'GABC', amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 when amount is missing', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: 'GABC', spender: 'GDEF' });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 with descriptive error when owner is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: INVALID, spender: ADDR_B, amount: 1000 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/owner/i);
    });

    it('returns 400 with descriptive error when spender is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: ADDR_A, spender: INVALID, amount: 1000 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/spender/i);
    });
  });

  // ── amount validation edge cases (burn / approve) ───────────────────────────

  describe('Amount validation edge cases (burn / approve)', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/token/burn')
        .send({ from: 'GABC', amount: 500 });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toHaveProperty('from', 'GABC');
      expect(res.body.data).toHaveProperty('amount', 500);
    });

    it('returns 400 when from is missing', async () => {
      const res = await request(app)
        .post('/api/token/burn')
        .send({ amount: 500 });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 when amount is missing', async () => {
      const res = await request(app)
        .post('/api/token/burn')
        .send({ from: 'GABC' });
      expect(res.status).toBe(400);
      expect(res.body).toHaveProperty('error');
    });

    it('returns 400 when amount is zero or negative', async () => {
      const resZero = await request(app)
        .post('/api/token/burn')
        .send({ from: 'GABC', amount: 0 });
      expect(resZero.status).toBe(400);
      expect(resZero.body).toHaveProperty('error');

      const resNegative = await request(app)
        .post('/api/token/burn')
        .send({ from: 'GABC', amount: -100 });
      expect(resNegative.status).toBe(400);
      expect(resNegative.body).toHaveProperty('error');
    });

    it('accepts zero amount (allowance reset)', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: 'GABC', spender: 'GDEF', amount: 0 });
      expect(res.status).toBe(202);
    });

    it('returns 400 when amount is negative', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: 'GABC', spender: 'GDEF', amount: -1 });
      expect(res.status).toBe(400);
    });

    it('returns 400 when amount is a non-numeric string', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: 'GABC', spender: 'GDEF', amount: 'abc' });
      expect(res.status).toBe(400);
    });

    it('returns 400 when amount is a boolean', async () => {
      const res = await request(app)
        .post('/api/token/approve')
        .send({ owner: 'GABC', spender: 'GDEF', amount: false });
      expect(res.status).toBe(400);
    });
  });

  // ── pause / unpause ─────────────────────────────────────────────────────────

  describe('POST /api/token/pause and /unpause', () => {
    it('pause returns 202', async () => {
      const res = await request(app).post('/api/token/pause').send({});
      expect(res.status).toBe(202);
    });

    it('unpause returns 202', async () => {
      const res = await request(app).post('/api/token/unpause').send({});
      expect(res.status).toBe(202);
    });
  });
});
