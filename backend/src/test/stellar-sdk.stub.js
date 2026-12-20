'use strict';

/**
 * Minimal stub for @stellar/stellar-sdk used as a Jest moduleNameMapper
 * fallback.  Any test suite that installs its own jest.mock factory for
 * '@stellar/stellar-sdk' will override this stub — the mapper only applies
 * when no per-suite factory is registered.
 *
 * The stub prevents Jest from loading the real SDK, whose ESM-only transitive
 * dependency (uint8array-extras) breaks Jest's CommonJS transform with:
 *   SyntaxError: Unexpected token 'export'
 */
module.exports = {
  Keypair: {
    fromSecret: jest.fn().mockReturnValue({ publicKey: () => 'GPUBKEY' }),
    random: jest.fn().mockReturnValue({
      secret: () => 'SDQFQ4RQMKL7K73TKA3Z6IUXWTUY3XMLHYQH7G4MREIOAG6GZFGIKORJ',
      publicKey: () => 'GPUBKEY',
    }),
  },
  nativeToScVal: jest.fn().mockReturnValue('mockScVal'),
  scValToNative: jest.fn().mockReturnValue(BigInt(0)),
  StrKey: {
    isValidEd25519PublicKey: jest.fn().mockReturnValue(true),
    encodeEd25519PublicKey: jest.fn().mockReturnValue(
      'GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF',
    ),
  },
  SorobanRpc: { Server: jest.fn() },
  Networks: {
    TESTNET: 'Test SDF Network ; September 2015',
    PUBLIC: 'Public Global Stellar Network ; September 2015',
  },
  TransactionBuilder: jest.fn(),
  BASE_FEE: '100',
  Contract: jest.fn(),
};
