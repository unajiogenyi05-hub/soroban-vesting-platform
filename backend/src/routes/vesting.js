'use strict';

/**
 * Vesting API Routes
 *
 * POST /api/vesting/schedule          — create a vesting schedule
 * GET  /api/vesting/schedule/:id      — get schedule details
 * GET  /api/vesting/claimable/:id     — get claimable amount
 * POST /api/vesting/claim             — claim vested tokens
 * POST /api/vesting/revoke            — revoke a schedule (admin)
 * POST /api/vesting/pause             — pause contract (admin)
 * POST /api/vesting/unpause           — unpause contract (admin)
 * GET  /api/vesting/beneficiary/:addr — list schedules for a beneficiary
 * GET  /api/vesting/count             — total schedule count
 * GET  /api/vesting/progress/:id      — full progress snapshot for a schedule
 * GET  /api/vesting/unvested/:id      — still-unvested amount for a schedule
 * GET  /api/vesting/schedules         — paginated list of schedules (?offset=&limit=, default limit 50)
 */

const { Router } = require('express');
const { nativeToScVal } = require('@stellar/stellar-sdk');
const { simulateContractCall } = require('../services/stellar');
const logger = require('../logger');
const { nonNegativeInteger } = require('../utils/validate');

const router = Router();

const CONTRACT_ID = process.env.VESTING_CONTRACT_ID || '';

// Default and maximum page size for GET /schedules.
// 50 is the documented default: it keeps the JSON payload well under typical
// gateway body limits even if every schedule carries a full set of fields.
const SCHEDULES_DEFAULT_LIMIT = 50;
const SCHEDULES_MAX_LIMIT = 50;

// ── Helpers ──────────────────────────────────────────────────────────────────

function contractIdMiddleware(req, res, next) {
  const id = req.body?.contractId || req.query?.contractId || CONTRACT_ID;
  if (!id) {
    return res.status(400).json({ error: 'contractId is required' });
  }
  req.contractId = id;
  next();
}

// ── Routes ───────────────────────────────────────────────────────────────────

/**
 * GET /api/vesting/schedule/:id
 * Returns on-chain schedule data (simulated read).
 *
 * Live branch: maps snake_case contract fields to documented camelCase names.
 *   total_amount    -> totalAmount    (string)
 *   claimed_amount  -> claimedAmount  (string)
 *   start_time      -> startTime
 *   cliff_duration  -> cliffDuration
 *   total_duration  -> totalDuration
 *   beneficiary, token and status passed through unchanged.
 *
 * Stub branch: returns the same key set with zeroed amounts and status Active
 * so a client written against VestingSchedule parses both branches.
 */
router.get('/schedule/:id', contractIdMiddleware, async (req, res, next) => {
  try {
    const scheduleId = BigInt(req.params.id);
    logger.info(`get_schedule id=${scheduleId}`);

    const isLive = !!(process.env.VESTING_CONTRACT_ID && process.env.SOURCE_SECRET_KEY);

    if (isLive) {
      try {
        const { scValToNative, Keypair: SdkKeypair } = require('@stellar/stellar-sdk');
        const sourceKeypair = SdkKeypair.fromSecret(process.env.SOURCE_SECRET_KEY);
        const simResult = await simulateContractCall({
          contractId: req.contractId,
          method: 'get_schedule',
          args: [nativeToScVal(scheduleId, { type: 'u64' })],
          sourceKeypair,
        });
        const raw = scValToNative(simResult.result.retval);
        return res.json({
          success: true,
          data: {
            id: Number(scheduleId),
            contractId: req.contractId,
            beneficiary: raw.beneficiary,
            token: raw.token,
            totalAmount: raw.total_amount.toString(),
            claimedAmount: raw.claimed_amount.toString(),
            startTime: Number(raw.start_time),
            cliffDuration: Number(raw.cliff_duration),
            totalDuration: Number(raw.total_duration),
            status: raw.status,
          },
        });
      } catch (simErr) {
        logger.error(`get_schedule simulation failed: ${simErr.message}`);
        return next(simErr);
      }
    }

    // Stub: same key set with zeroed amounts and status Active.
    res.json({
      success: true,
      data: {
        id: Number(scheduleId),
        contractId: req.contractId,
        beneficiary: null,
        token: null,
        totalAmount: '0',
        claimedAmount: '0',
        startTime: 0,
        cliffDuration: 0,
        totalDuration: 0,
        status: 'Active',
        note: 'Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data.',
      },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * GET /api/vesting/claimable/:id
 */
router.get('/claimable/:id', contractIdMiddleware, async (req, res, next) => {
  try {
    res.json({
      success: true,
      data: {
        scheduleId: Number(req.params.id),
        claimableAmount: '0',
        note: 'Set VESTING_CONTRACT_ID to query live contract.',
      },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * GET /api/vesting/progress/:id
 *
 * Returns a full progress snapshot for a schedule: totalAmount, claimed,
 * vested, claimable, unvested and status.  All amounts are returned as strings
 * so large i128 values survive JSON serialisation.
 *
 * Maps to the contract's get_vesting_progress read-only view (no TTL bump).
 *
 * Stub: same key set with zero amounts so clients can be built against the
 * documented VestingProgress type without a live contract.
 */
router.get('/progress/:id', contractIdMiddleware, async (req, res, next) => {
  try {
    let scheduleId;
    try {
      scheduleId = BigInt(req.params.id);
      if (scheduleId <= 0n) throw new Error('non-positive');
    } catch {
      return res.status(400).json({ error: 'scheduleId must be a positive integer' });
    }

    logger.info(`get_vesting_progress id=${scheduleId}`);

    const isLive = !!(process.env.VESTING_CONTRACT_ID && process.env.SOURCE_SECRET_KEY);

    if (isLive) {
      try {
        const { scValToNative, Keypair: SdkKeypair } = require('@stellar/stellar-sdk');
        const sourceKeypair = SdkKeypair.fromSecret(process.env.SOURCE_SECRET_KEY);
        const simResult = await simulateContractCall({
          contractId: req.contractId,
          method: 'get_vesting_progress',
          args: [nativeToScVal(scheduleId, { type: 'u64' })],
          sourceKeypair,
        });
        const raw = scValToNative(simResult.result.retval);
        return res.json({
          success: true,
          data: {
            id: Number(scheduleId),
            contractId: req.contractId,
            totalAmount: raw.total_amount.toString(),
            claimed: raw.claimed.toString(),
            vested: raw.vested.toString(),
            claimable: raw.claimable.toString(),
            unvested: raw.unvested.toString(),
            status: raw.status,
          },
        });
      } catch (simErr) {
        logger.error(`get_vesting_progress simulation failed: ${simErr.message}`);
        return next(simErr);
      }
    }

    res.json({
      success: true,
      data: {
        id: Number(scheduleId),
        contractId: req.contractId,
        totalAmount: '0',
        claimed: '0',
        vested: '0',
        claimable: '0',
        unvested: '0',
        status: 'Active',
        note: 'Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data.',
      },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * GET /api/vesting/unvested/:id
 *
 * Returns the still-unvested amount for a schedule as a string.
 * Maps to the contract's get_unvested_amount read-only view (no TTL bump).
 *
 * Stub: { id, contractId, unvested: '0', note }.
 */
router.get('/unvested/:id', contractIdMiddleware, async (req, res, next) => {
  try {
    let scheduleId;
    try {
      scheduleId = BigInt(req.params.id);
      if (scheduleId <= 0n) throw new Error('non-positive');
    } catch {
      return res.status(400).json({ error: 'scheduleId must be a positive integer' });
    }

    logger.info(`get_unvested_amount id=${scheduleId}`);

    const isLive = !!(process.env.VESTING_CONTRACT_ID && process.env.SOURCE_SECRET_KEY);

    if (isLive) {
      try {
        const { scValToNative, Keypair: SdkKeypair } = require('@stellar/stellar-sdk');
        const sourceKeypair = SdkKeypair.fromSecret(process.env.SOURCE_SECRET_KEY);
        const simResult = await simulateContractCall({
          contractId: req.contractId,
          method: 'get_unvested_amount',
          args: [nativeToScVal(scheduleId, { type: 'u64' })],
          sourceKeypair,
        });
        const raw = scValToNative(simResult.result.retval);
        return res.json({
          success: true,
          data: {
            id: Number(scheduleId),
            contractId: req.contractId,
            unvested: raw.toString(),
          },
        });
      } catch (simErr) {
        logger.error(`get_unvested_amount simulation failed: ${simErr.message}`);
        return next(simErr);
      }
    }

    res.json({
      success: true,
      data: {
        id: Number(scheduleId),
        contractId: req.contractId,
        unvested: '0',
        note: 'Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data.',
      },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * GET /api/vesting/schedules
 *
 * Returns a paginated list of schedule summaries.
 * Query params: offset (default 0), limit (default 50, max 50).
 *
 * Default limit is 50: this protects the JSON payload size and matches the
 * contract's get_schedules_paginated read-only view which also takes an offset
 * and a limit.  Callers must pass explicit pagination params to retrieve pages
 * beyond the first.
 *
 * Returns 400 when offset or limit are non-integers, negative, or when limit
 * exceeds 50.
 */
router.get('/schedules', contractIdMiddleware, async (req, res, next) => {
  try {
    const rawOffset = req.query.offset !== undefined ? req.query.offset : '0';
    const rawLimit = req.query.limit !== undefined ? req.query.limit : String(SCHEDULES_DEFAULT_LIMIT);

    const offsetCheck = nonNegativeInteger(rawOffset);
    if (!offsetCheck.valid) {
      return res.status(400).json({ error: `offset: ${offsetCheck.message}` });
    }
    const limitCheck = nonNegativeInteger(rawLimit);
    if (!limitCheck.valid) {
      return res.status(400).json({ error: `limit: ${limitCheck.message}` });
    }

    const offset = Number(rawOffset);
    const limit = Number(rawLimit);

    if (limit > SCHEDULES_MAX_LIMIT) {
      return res.status(400).json({ error: `limit must not exceed ${SCHEDULES_MAX_LIMIT}` });
    }
    if (limit === 0) {
      return res.status(400).json({ error: 'limit must be a positive integer' });
    }

    logger.info(`get_schedules_paginated offset=${offset} limit=${limit}`);

    const isLive = !!(process.env.VESTING_CONTRACT_ID && process.env.SOURCE_SECRET_KEY);

    if (isLive) {
      try {
        const { scValToNative, Keypair: SdkKeypair } = require('@stellar/stellar-sdk');
        const sourceKeypair = SdkKeypair.fromSecret(process.env.SOURCE_SECRET_KEY);
        const simResult = await simulateContractCall({
          contractId: req.contractId,
          method: 'get_schedules_paginated',
          args: [
            nativeToScVal(BigInt(offset), { type: 'u64' }),
            nativeToScVal(BigInt(limit), { type: 'u64' }),
          ],
          sourceKeypair,
        });
        const rawItems = scValToNative(simResult.result.retval);
        const items = rawItems.map((raw, i) => ({
          id: offset + i,
          beneficiary: raw.beneficiary,
          token: raw.token,
          totalAmount: raw.total_amount.toString(),
          claimedAmount: raw.claimed_amount.toString(),
          startTime: Number(raw.start_time),
          cliffDuration: Number(raw.cliff_duration),
          totalDuration: Number(raw.total_duration),
          status: raw.status,
        }));
        return res.json({
          success: true,
          data: {
            contractId: req.contractId,
            offset,
            limit,
            items,
          },
        });
      } catch (simErr) {
        logger.error(`get_schedules_paginated simulation failed: ${simErr.message}`);
        return next(simErr);
      }
    }

    res.json({
      success: true,
      data: {
        contractId: req.contractId,
        offset,
        limit,
        items: [],
        note: 'Connect VESTING_CONTRACT_ID and SOURCE_SECRET_KEY to read live data.',
      },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * POST /api/vesting/schedule
 * Body: { contractId, from, beneficiary, tokenAddress, totalAmount,
 *         startTime, cliffDuration, totalDuration, signerKey }
 */
router.post('/schedule', contractIdMiddleware, async (req, res, next) => {
  try {
    const {
      from, beneficiary, tokenAddress, totalAmount,
      startTime, cliffDuration, totalDuration,
    } = req.body;

    if (!from || !beneficiary || !tokenAddress || !totalAmount) {
      return res.status(400).json({ error: 'Missing required fields' });
    }
    if (Number(totalAmount) <= 0) {
      return res.status(400).json({ error: 'totalAmount must be positive' });
    }
    if (Number(cliffDuration) > Number(totalDuration)) {
      return res.status(400).json({ error: 'cliffDuration cannot exceed totalDuration' });
    }

    logger.info(`create_schedule from=${from} beneficiary=${beneficiary} amount=${totalAmount}`);

    res.status(202).json({
      success: true,
      message: 'Schedule creation queued. Sign and submit the transaction.',
      data: {
        contractId: req.contractId,
        from,
        beneficiary,
        tokenAddress,
        totalAmount,
        startTime: startTime || Math.floor(Date.now() / 1000),
        cliffDuration: cliffDuration || 0,
        totalDuration,
      },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * POST /api/vesting/claim
 * Body: { contractId, scheduleId, beneficiary }
 */
router.post('/claim', contractIdMiddleware, async (req, res, next) => {
  try {
    const { scheduleId, beneficiary } = req.body;
    if (!scheduleId || !beneficiary) {
      return res.status(400).json({ error: 'scheduleId and beneficiary are required' });
    }
    logger.info(`claim scheduleId=${scheduleId} by=${beneficiary}`);
    res.status(202).json({
      success: true,
      message: 'Claim transaction ready for signing.',
      data: { scheduleId, beneficiary, contractId: req.contractId },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * POST /api/vesting/revoke
 * Body: { contractId, scheduleId, recipient, adminKey }
 */
router.post('/revoke', contractIdMiddleware, async (req, res, next) => {
  try {
    const { scheduleId, recipient } = req.body;
    if (!scheduleId || !recipient) {
      return res.status(400).json({ error: 'scheduleId and recipient are required' });
    }
    logger.info(`revoke scheduleId=${scheduleId} recipient=${recipient}`);
    res.status(202).json({
      success: true,
      message: 'Revoke transaction ready for signing.',
      data: { scheduleId, recipient, contractId: req.contractId },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * POST /api/vesting/pause
 */
router.post('/pause', contractIdMiddleware, async (req, res, next) => {
  try {
    logger.info(`pause contractId=${req.contractId}`);
    res.status(202).json({ success: true, message: 'Pause transaction ready.' });
  } catch (err) {
    next(err);
  }
});

/**
 * POST /api/vesting/unpause
 */
router.post('/unpause', contractIdMiddleware, async (req, res, next) => {
  try {
    logger.info(`unpause contractId=${req.contractId}`);
    res.status(202).json({ success: true, message: 'Unpause transaction ready.' });
  } catch (err) {
    next(err);
  }
});

/**
 * GET /api/vesting/beneficiary/:addr
 */
router.get('/beneficiary/:addr', contractIdMiddleware, async (req, res, next) => {
  try {
    const { addr } = req.params;
    logger.info(`get_beneficiary_schedules addr=${addr}`);
    res.json({
      success: true,
      data: { beneficiary: addr, scheduleIds: [], contractId: req.contractId },
    });
  } catch (err) {
    next(err);
  }
});

/**
 * GET /api/vesting/count
 */
router.get('/count', contractIdMiddleware, async (req, res, next) => {
  try {
    res.json({ success: true, data: { count: 0, contractId: req.contractId } });
  } catch (err) {
    next(err);
  }
});

module.exports = router;
