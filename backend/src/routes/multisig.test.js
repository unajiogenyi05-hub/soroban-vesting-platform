'use strict';

const request = require('supertest');

jest.mock('../services/stellar', () => ({
  simulateContractCall: jest.fn().mockResolvedValue({ result: 'stub' }),
  NETWORK_PASSPHRASE: 'Test SDF Network ; September 2015',
  RPC_URL: 'https://soroban-testnet.stellar.org',
}));

process.env.MULTISIG_CONTRACT_ID = 'CTEST0000000000000000000000000000000000000000000000000000';

const app = require('../index');

// Valid 56-character G-addresses (G + 55 uppercase base32 chars [A-Z2-7]).
const ADDR_A  = 'G' + 'A'.repeat(55); // GAAAA...A
const ADDR_B  = 'G' + 'B'.repeat(55); // GBBBB...B
const INVALID = 'GABC';               // too short, clearly invalid

describe('Multisig routes', () => {
  describe('POST /api/multisig/proposal', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/multisig/proposal')
        .send({ proposer: ADDR_A, description: 'create_schedule' });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
    });

    it('returns 400 when proposer missing', async () => {
      const res = await request(app)
        .post('/api/multisig/proposal')
        .send({ description: 'test' });
      expect(res.status).toBe(400);
    });

    it('returns 400 when description missing', async () => {
      const res = await request(app)
        .post('/api/multisig/proposal')
        .send({ proposer: ADDR_A });
      expect(res.status).toBe(400);
    });

    it('returns 400 with descriptive error when proposer is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/multisig/proposal')
        .send({ proposer: INVALID, description: 'test' });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/proposer/i);
    });
  });

  describe('GET /api/multisig/proposal/:id', () => {
    it('returns proposal stub', async () => {
      const res = await request(app).get('/api/multisig/proposal/1');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data.id).toBe(1);
    });
  });

  describe('POST /api/multisig/confirm', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/multisig/confirm')
        .send({ owner: ADDR_A, proposalId: 1 });
      expect(res.status).toBe(202);
    });

    it('returns 400 when fields missing', async () => {
      const res = await request(app).post('/api/multisig/confirm').send({});
      expect(res.status).toBe(400);
    });

    it('returns 400 with descriptive error when owner is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/multisig/confirm')
        .send({ owner: INVALID, proposalId: 1 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/owner/i);
    });
  });

  describe('POST /api/multisig/revoke-confirm', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/multisig/revoke-confirm')
        .send({ owner: ADDR_A, proposalId: 1 });
      expect(res.status).toBe(202);
    });

    it('returns 400 when fields missing', async () => {
      const res = await request(app).post('/api/multisig/revoke-confirm').send({});
      expect(res.status).toBe(400);
    });

    it('returns 400 with descriptive error when owner is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/multisig/revoke-confirm')
        .send({ owner: INVALID, proposalId: 1 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/owner/i);
    });
  });

  describe('POST /api/multisig/execute', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/multisig/execute')
        .send({ proposalId: 1 });
      expect(res.status).toBe(202);
    });

    it('returns 400 when proposalId missing', async () => {
      const res = await request(app).post('/api/multisig/execute').send({});
      expect(res.status).toBe(400);
    });
  });

  describe('POST /api/multisig/cancel', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/multisig/cancel')
        .send({ caller: ADDR_A, proposalId: 1 });
      expect(res.status).toBe(202);
    });

    it('returns 400 when fields missing', async () => {
      const res = await request(app).post('/api/multisig/cancel').send({});
      expect(res.status).toBe(400);
    });

    it('returns 400 with descriptive error when caller is an invalid Stellar address', async () => {
      const res = await request(app)
        .post('/api/multisig/cancel')
        .send({ caller: INVALID, proposalId: 1 });
      expect(res.status).toBe(400);
      expect(res.body.error).toMatch(/caller/i);
    });
  });

  describe('GET /api/multisig/owners', () => {
    it('returns owners list', async () => {
      const res = await request(app).get('/api/multisig/owners');
      expect(res.status).toBe(200);
      expect(Array.isArray(res.body.data.owners)).toBe(true);
    });
  });

  describe('GET /api/multisig/threshold', () => {
    it('returns threshold', async () => {
      const res = await request(app).get('/api/multisig/threshold');
      expect(res.status).toBe(200);
      expect(res.body.data).toHaveProperty('threshold');
    });
  });
});
