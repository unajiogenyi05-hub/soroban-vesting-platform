'use strict';

const request = require('supertest');

// Stub stellar service before requiring the app so routes don't need real RPC.
jest.mock('../services/stellar', () => ({
  simulateContractCall: jest.fn().mockResolvedValue({ result: 'stub' }),
  NETWORK_PASSPHRASE: 'Test SDF Network ; September 2015',
  RPC_URL: 'https://soroban-testnet.stellar.org',
}));

// Provide a contractId via env so contractIdMiddleware passes.
process.env.VESTING_CONTRACT_ID = 'CTEST0000000000000000000000000000000000000000000000000000';

const app = require('../index');

describe('Vesting routes', () => {
  // ── GET /schedule/:id ──────────────────────────────────────────────────────
  describe('GET /api/vesting/schedule/:id', () => {
    it('returns schedule stub for a valid id', async () => {
      const res = await request(app).get('/api/vesting/schedule/1');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data.id).toBe(1);
    });
  });

  // ── GET /claimable/:id ─────────────────────────────────────────────────────
  describe('GET /api/vesting/claimable/:id', () => {
    it('returns claimable stub', async () => {
      const res = await request(app).get('/api/vesting/claimable/1');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toHaveProperty('claimableAmount');
    });
  });

  // ── POST /schedule ─────────────────────────────────────────────────────────
  describe('POST /api/vesting/schedule', () => {
    const valid = {
      from: 'GABC1234567890123456789012345678901234567890123456789012',
      beneficiary: 'GDEF1234567890123456789012345678901234567890123456789012',
      tokenAddress: 'GHIJ1234567890123456789012345678901234567890123456789012',
      totalAmount: 100000,
      totalDuration: 100,
    };

    it('returns 202 with valid body', async () => {
      const res = await request(app).post('/api/vesting/schedule').send(valid);
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
    });

    it('returns 400 when required fields are missing', async () => {
      const res = await request(app).post('/api/vesting/schedule').send({});
      expect(res.status).toBe(400);
      expect(res.body.error).toBeDefined();
    });

    it('returns 400 when totalAmount is not positive', async () => {
      const res = await request(app)
        .post('/api/vesting/schedule')
        .send({ ...valid, totalAmount: 0 });
      expect(res.status).toBe(400);
    });

    it('returns 400 when cliffDuration exceeds totalDuration', async () => {
      const res = await request(app)
        .post('/api/vesting/schedule')
        .send({ ...valid, cliffDuration: 200, totalDuration: 100 });
      expect(res.status).toBe(400);
    });
  });

  // ── POST /claim ────────────────────────────────────────────────────────────
  describe('POST /api/vesting/claim', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/vesting/claim')
        .send({ scheduleId: 1, beneficiary: 'GABC123' });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
    });

    it('returns 400 when scheduleId is missing', async () => {
      const res = await request(app)
        .post('/api/vesting/claim')
        .send({ beneficiary: 'GABC123' });
      expect(res.status).toBe(400);
    });

    it('returns 400 when beneficiary is missing', async () => {
      const res = await request(app)
        .post('/api/vesting/claim')
        .send({ scheduleId: 1 });
      expect(res.status).toBe(400);
    });
  });

  // ── POST /revoke ───────────────────────────────────────────────────────────
  describe('POST /api/vesting/revoke', () => {
    it('returns 202 with valid body', async () => {
      const res = await request(app)
        .post('/api/vesting/revoke')
        .send({ scheduleId: 1, recipient: 'GABC123' });
      expect(res.status).toBe(202);
      expect(res.body.success).toBe(true);
    });

    it('returns 400 when fields are missing', async () => {
      const res = await request(app).post('/api/vesting/revoke').send({});
      expect(res.status).toBe(400);
    });
  });

  // ── POST /pause & /unpause ─────────────────────────────────────────────────
  describe('POST /api/vesting/pause and /unpause', () => {
    it('pause returns 202', async () => {
      const res = await request(app).post('/api/vesting/pause').send({});
      expect(res.status).toBe(202);
    });

    it('unpause returns 202', async () => {
      const res = await request(app).post('/api/vesting/unpause').send({});
      expect(res.status).toBe(202);
    });
  });

  // ── GET /beneficiary/:addr ─────────────────────────────────────────────────
  describe('GET /api/vesting/beneficiary/:addr', () => {
    it('returns schedule ids list', async () => {
      const res = await request(app).get('/api/vesting/beneficiary/GABC123');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(Array.isArray(res.body.data.scheduleIds)).toBe(true);
    });
  });

  // ── GET /count ─────────────────────────────────────────────────────────────
  describe('GET /api/vesting/count', () => {
    it('returns count', async () => {
      const res = await request(app).get('/api/vesting/count');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      expect(res.body.data).toHaveProperty('count');
    });
  });

  // ── GET /progress/:id ──────────────────────────────────────────────────────
  describe('GET /api/vesting/progress/:id', () => {
    it('returns progress stub with all documented fields', async () => {
      const res = await request(app).get('/api/vesting/progress/1');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      const d = res.body.data;
      expect(d.id).toBe(1);
      expect(d).toHaveProperty('totalAmount');
      expect(d).toHaveProperty('claimed');
      expect(d).toHaveProperty('vested');
      expect(d).toHaveProperty('claimable');
      expect(d).toHaveProperty('unvested');
      expect(d).toHaveProperty('status');
      expect(d.note).toBeDefined();
    });

    it('stub returns amounts as strings', async () => {
      const res = await request(app).get('/api/vesting/progress/2');
      const d = res.body.data;
      expect(typeof d.totalAmount).toBe('string');
      expect(typeof d.claimed).toBe('string');
      expect(typeof d.vested).toBe('string');
      expect(typeof d.claimable).toBe('string');
      expect(typeof d.unvested).toBe('string');
    });

    it('returns 400 for a non-numeric id', async () => {
      const res = await request(app).get('/api/vesting/progress/abc');
      expect(res.status).toBe(400);
    });

    it('returns 400 for id zero', async () => {
      const res = await request(app).get('/api/vesting/progress/0');
      expect(res.status).toBe(400);
    });

    it('returns 400 for a negative id', async () => {
      const res = await request(app).get('/api/vesting/progress/-1');
      expect(res.status).toBe(400);
    });
  });

  // ── GET /unvested/:id ──────────────────────────────────────────────────────
  describe('GET /api/vesting/unvested/:id', () => {
    it('returns unvested stub', async () => {
      const res = await request(app).get('/api/vesting/unvested/1');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      const d = res.body.data;
      expect(d.id).toBe(1);
      expect(d).toHaveProperty('unvested');
      expect(d.note).toBeDefined();
    });

    it('stub returns unvested as a string', async () => {
      const res = await request(app).get('/api/vesting/unvested/1');
      expect(typeof res.body.data.unvested).toBe('string');
    });

    it('returns 400 for a non-numeric id', async () => {
      const res = await request(app).get('/api/vesting/unvested/abc');
      expect(res.status).toBe(400);
    });

    it('returns 400 for id zero', async () => {
      const res = await request(app).get('/api/vesting/unvested/0');
      expect(res.status).toBe(400);
    });

    it('returns 400 for a negative id', async () => {
      const res = await request(app).get('/api/vesting/unvested/-5');
      expect(res.status).toBe(400);
    });
  });

  // ── GET /schedules ─────────────────────────────────────────────────────────
  describe('GET /api/vesting/schedules', () => {
    it('returns a paginated stub with default pagination', async () => {
      const res = await request(app).get('/api/vesting/schedules');
      expect(res.status).toBe(200);
      expect(res.body.success).toBe(true);
      const d = res.body.data;
      expect(d).toHaveProperty('offset');
      expect(d).toHaveProperty('limit');
      expect(Array.isArray(d.items)).toBe(true);
      expect(d.offset).toBe(0);
      expect(d.limit).toBe(50);
      expect(d.note).toBeDefined();
    });

    it('accepts explicit offset and limit', async () => {
      const res = await request(app).get('/api/vesting/schedules?offset=10&limit=5');
      expect(res.status).toBe(200);
      expect(res.body.data.offset).toBe(10);
      expect(res.body.data.limit).toBe(5);
    });

    it('returns 400 when limit exceeds 50', async () => {
      const res = await request(app).get('/api/vesting/schedules?limit=51');
      expect(res.status).toBe(400);
    });

    it('returns 400 when limit is zero', async () => {
      const res = await request(app).get('/api/vesting/schedules?limit=0');
      expect(res.status).toBe(400);
    });

    it('returns 400 when limit is negative', async () => {
      const res = await request(app).get('/api/vesting/schedules?limit=-1');
      expect(res.status).toBe(400);
    });

    it('returns 400 when offset is negative', async () => {
      const res = await request(app).get('/api/vesting/schedules?offset=-1');
      expect(res.status).toBe(400);
    });

    it('returns 400 when offset is a non-numeric string', async () => {
      const res = await request(app).get('/api/vesting/schedules?offset=abc');
      expect(res.status).toBe(400);
    });

    it('returns 400 when limit is a non-numeric string', async () => {
      const res = await request(app).get('/api/vesting/schedules?limit=xyz');
      expect(res.status).toBe(400);
    });
  });
});
