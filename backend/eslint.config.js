'use strict';

const js = require('@eslint/js');
const globals = require('globals');

/**
 * Flat ESLint configuration for ESLint 9+.
 *
 * Carries over all settings from the removed .eslintrc.json:
 *   - eslint:recommended ruleset
 *   - Node.js and Jest globals
 *   - no-unused-vars with argsIgnorePattern for _ and next
 *   - no-console off
 */
module.exports = [
  js.configs.recommended,
  {
    languageOptions: {
      ecmaVersion: 'latest',
      sourceType: 'commonjs',
      globals: {
        ...globals.node,
        ...globals.jest,
      },
    },
    rules: {
      'no-unused-vars': ['warn', { argsIgnorePattern: '^_|next' }],
      'no-console': 'off',
    },
  },
];
