'use strict';

const { positiveInteger, positiveAmount, nonNegativeInteger } = require('./validate');

describe('positiveInteger', () => {
  it('accepts a positive integer', () => {
    expect(positiveInteger(1).valid).toBe(true);
    expect(positiveInteger(100).valid).toBe(true);
  });

  it('accepts a numeric string', () => {
    expect(positiveInteger('5').valid).toBe(true);
    expect(positiveInteger('999').valid).toBe(true);
  });

  it('rejects zero', () => {
    expect(positiveInteger(0).valid).toBe(false);
    expect(positiveInteger('0').valid).toBe(false);
  });

  it('rejects a negative number', () => {
    expect(positiveInteger(-1).valid).toBe(false);
    expect(positiveInteger('-5').valid).toBe(false);
  });

  it('rejects a non-numeric string', () => {
    expect(positiveInteger('abc').valid).toBe(false);
    expect(positiveInteger('').valid).toBe(false);
  });

  it('rejects a boolean', () => {
    expect(positiveInteger(true).valid).toBe(false);
    expect(positiveInteger(false).valid).toBe(false);
  });

  it('rejects an object', () => {
    expect(positiveInteger({}).valid).toBe(false);
    expect(positiveInteger([]).valid).toBe(false);
  });

  it('rejects null', () => {
    expect(positiveInteger(null).valid).toBe(false);
  });

  it('rejects a non-integer number', () => {
    expect(positiveInteger(1.5).valid).toBe(false);
  });
});

describe('positiveAmount', () => {
  it('accepts a positive number', () => {
    expect(positiveAmount(100).valid).toBe(true);
    expect(positiveAmount(0.1).valid).toBe(true);
  });

  it('accepts a numeric string', () => {
    expect(positiveAmount('50').valid).toBe(true);
    expect(positiveAmount('0.01').valid).toBe(true);
  });

  it('rejects zero by default', () => {
    expect(positiveAmount(0).valid).toBe(false);
    expect(positiveAmount('0').valid).toBe(false);
  });

  it('accepts zero when allowZero is true', () => {
    expect(positiveAmount(0, { allowZero: true }).valid).toBe(true);
    expect(positiveAmount('0', { allowZero: true }).valid).toBe(true);
  });

  it('rejects a negative number', () => {
    expect(positiveAmount(-1).valid).toBe(false);
    expect(positiveAmount(-0.5, { allowZero: true }).valid).toBe(false);
  });

  it('rejects a non-numeric string', () => {
    expect(positiveAmount('abc').valid).toBe(false);
  });

  it('rejects a boolean', () => {
    expect(positiveAmount(true).valid).toBe(false);
    expect(positiveAmount(false).valid).toBe(false);
  });

  it('rejects an object', () => {
    expect(positiveAmount({}).valid).toBe(false);
  });

  it('rejects null', () => {
    expect(positiveAmount(null).valid).toBe(false);
  });
});

describe('nonNegativeInteger', () => {
  it('accepts zero', () => {
    expect(nonNegativeInteger(0).valid).toBe(true);
    expect(nonNegativeInteger('0').valid).toBe(true);
  });

  it('accepts a positive integer', () => {
    expect(nonNegativeInteger(10).valid).toBe(true);
  });

  it('rejects a negative number', () => {
    expect(nonNegativeInteger(-1).valid).toBe(false);
  });

  it('rejects a non-integer', () => {
    expect(nonNegativeInteger(1.5).valid).toBe(false);
  });

  it('rejects a boolean', () => {
    expect(nonNegativeInteger(true).valid).toBe(false);
  });

  it('rejects a non-numeric string', () => {
    expect(nonNegativeInteger('abc').valid).toBe(false);
  });
});
