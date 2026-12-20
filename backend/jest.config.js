'use strict';

/**
 * Jest configuration for the backend.
 *
 * Key addition: moduleNameMapper maps @stellar/stellar-sdk to a small stub
 * module so any test suite that does NOT install its own jest.mock factory
 * (e.g. app.test.js, error-handler.test.js, health.test.js, multisig.test.js)
 * still loads without hitting the real SDK's ESM-only transitive dependency
 * (uint8array-extras), which breaks Jest's CommonJS transform with:
 *   SyntaxError: Unexpected token 'export'
 *
 * Suites that call jest.mock('@stellar/stellar-sdk', factory) continue to use
 * their own factory — per-suite mocks always take precedence over the mapper.
 */
module.exports = {
  testEnvironment: 'node',
  coverageDirectory: 'coverage',
  collectCoverageFrom: ['src/**/*.js'],
  moduleNameMapper: {
    '^@stellar/stellar-sdk$': '<rootDir>/src/test/stellar-sdk.stub.js',
  },
};
