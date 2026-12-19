'use strict';

/**
 * Validation helpers for route handlers.
 *
 * All helpers return { valid: true } on success or { valid: false, message: string } on failure,
 * so callers can pass the message directly to the client without constructing it inline.
 */

/**
 * Accept a positive integer (> 0).  Accepts numeric strings.
 * Rejects NaN, booleans, objects, zero, negatives, and non-integers.
 *
 * @param {unknown} value
 * @returns {{ valid: boolean, message?: string }}
 */
function positiveInteger(value) {
  const n = Number(value);
  if (typeof value === 'boolean' || typeof value === 'object' || value === null) {
    return { valid: false, message: 'must be a positive integer' };
  }
  if (!Number.isFinite(n) || !Number.isInteger(n) || n <= 0) {
    return { valid: false, message: 'must be a positive integer' };
  }
  return { valid: true };
}

/**
 * Accept a positive amount (> 0 by default; set allowZero to accept >= 0).
 * Accepts numeric strings.  Rejects NaN, booleans, objects, and—unless
 * allowZero is true—zero.
 *
 * @param {unknown} value
 * @param {{ allowZero?: boolean }} [opts]
 * @returns {{ valid: boolean, message?: string }}
 */
function positiveAmount(value, { allowZero = false } = {}) {
  if (typeof value === 'boolean' || typeof value === 'object' || value === null) {
    return { valid: false, message: allowZero ? 'amount must be a non-negative number' : 'amount must be positive' };
  }
  const n = Number(value);
  if (!Number.isFinite(n)) {
    return { valid: false, message: allowZero ? 'amount must be a non-negative number' : 'amount must be positive' };
  }
  if (allowZero ? n < 0 : n <= 0) {
    return { valid: false, message: allowZero ? 'amount must be a non-negative number' : 'amount must be positive' };
  }
  return { valid: true };
}

/**
 * Accept a non-negative integer (>= 0).  Convenience wrapper used for
 * pagination offsets.
 *
 * @param {unknown} value
 * @returns {{ valid: boolean, message?: string }}
 */
function nonNegativeInteger(value) {
  const n = Number(value);
  if (typeof value === 'boolean' || typeof value === 'object' || value === null) {
    return { valid: false, message: 'must be a non-negative integer' };
  }
  if (!Number.isFinite(n) || !Number.isInteger(n) || n < 0) {
    return { valid: false, message: 'must be a non-negative integer' };
  }
  return { valid: true };
}

module.exports = { positiveInteger, positiveAmount, nonNegativeInteger };
