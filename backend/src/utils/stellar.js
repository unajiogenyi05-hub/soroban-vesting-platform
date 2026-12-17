'use strict';

/**
 * Stellar address utilities shared across route modules.
 */

/**
 * Return true if `addr` is a valid Stellar public key.
 *
 * A Stellar public key (G-address) is a base32-encoded 56-character string
 * starting with 'G' followed by 55 uppercase letters or digits 2-7.
 *
 * @param {unknown} addr
 * @returns {boolean}
 */
function isValidStellarAddress(addr) {
  return typeof addr === 'string' && /^G[A-Z2-7]{55}$/.test(addr);
}

module.exports = { isValidStellarAddress };
