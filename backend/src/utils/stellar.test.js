'use strict';

const { isValidStellarAddress } = require('./stellar');

// A valid 56-character G-address: 'G' + 55 uppercase base32 chars [A-Z2-7].
const VALID = 'G' + 'A'.repeat(55);

describe('isValidStellarAddress', () => {
  it('accepts a valid 56-char G-address', () => {
    expect(isValidStellarAddress(VALID)).toBe(true);
  });

  it('accepts addresses containing digits 2-7', () => {
    // Replace characters 1-6 with the digits allowed in base32.
    const withDigits = 'G' + '2345672345672345672345672345672345672345672345672345672';
    expect(isValidStellarAddress(withDigits)).toBe(true);
  });

  it('rejects an address shorter than 56 characters', () => {
    expect(isValidStellarAddress(VALID.slice(0, 55))).toBe(false);
  });

  it('rejects an address longer than 56 characters', () => {
    expect(isValidStellarAddress(VALID + 'A')).toBe(false);
  });

  it('rejects an address that does not start with G', () => {
    // Replace the leading G with A — still 56 chars, still uppercase base32.
    expect(isValidStellarAddress('A' + VALID.slice(1))).toBe(false);
  });

  it('rejects an address with lowercase letters', () => {
    expect(isValidStellarAddress(VALID.toLowerCase())).toBe(false);
  });

  it('rejects an address containing an invalid character (1 or 8)', () => {
    // '1' and '8' are not in the base32 alphabet (A-Z, 2-7).
    const withOne   = 'G1' + 'A'.repeat(54);
    const withEight = 'G8' + 'A'.repeat(54);
    expect(isValidStellarAddress(withOne)).toBe(false);
    expect(isValidStellarAddress(withEight)).toBe(false);
  });

  it('rejects an empty string', () => {
    expect(isValidStellarAddress('')).toBe(false);
  });

  it('rejects null', () => {
    expect(isValidStellarAddress(null)).toBe(false);
  });

  it('rejects undefined', () => {
    expect(isValidStellarAddress(undefined)).toBe(false);
  });

  it('rejects a number', () => {
    expect(isValidStellarAddress(12345)).toBe(false);
  });

  it('rejects an object', () => {
    expect(isValidStellarAddress({})).toBe(false);
  });
});
