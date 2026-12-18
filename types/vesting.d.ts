/**
 * TypeScript type definitions for the Soroban Vesting Platform API.
 *
 * All amount fields that map to Soroban i128 values are serialised as strings
 * so large values survive JSON.  Clients must parse them with BigInt() or a
 * big-number library before performing arithmetic.
 */

// ── Shared ───────────────────────────────────────────────────────────────────

/** The lifecycle status of a vesting schedule. */
export type ScheduleStatus = 'Active' | 'Completed' | 'Revoked';

// ── Schedule ─────────────────────────────────────────────────────────────────

/**
 * Full schedule data as returned by GET /api/vesting/schedule/:id.
 *
 * Both the stub branch (note present) and the live branch share this shape,
 * so clients can parse either without branching on the response.
 *
 * stub branch: amounts are "0", beneficiary/token are null, note is present.
 * live branch: amounts are real i128 strings, beneficiary/token are set.
 */
export interface VestingSchedule {
  /** Schedule ID (u64 on-chain, number here). */
  id: number;
  contractId: string;
  /** Beneficiary Stellar address; null in stub responses. */
  beneficiary: string | null;
  /** Token contract ID; null in stub responses. */
  token: string | null;
  /** Total scheduled amount as an i128 string. */
  totalAmount: string;
  /** Amount already claimed as an i128 string. */
  claimedAmount: string;
  /** Schedule start time (Unix timestamp). */
  startTime: number;
  /** Cliff duration in seconds. */
  cliffDuration: number;
  /** Total vesting duration in seconds. */
  totalDuration: number;
  status: ScheduleStatus;
  /** Explanatory note; present only in stub responses. */
  note?: string;
}

// ── Progress ─────────────────────────────────────────────────────────────────

/**
 * Full progress snapshot as returned by GET /api/vesting/progress/:id.
 *
 * Maps to the contract's get_vesting_progress read-only view.
 * All amount fields are i128 strings.
 *
 * stub branch: all amounts are "0", status is Active, note is present.
 */
export interface VestingProgress {
  id: number;
  contractId: string;
  /** Total scheduled amount as an i128 string. */
  totalAmount: string;
  /** Amount already claimed as an i128 string. */
  claimed: string;
  /** Amount vested so far (claimed + claimable) as an i128 string. */
  vested: string;
  /** Currently claimable amount (vested − claimed) as an i128 string. */
  claimable: string;
  /** Amount not yet vested as an i128 string. */
  unvested: string;
  status: ScheduleStatus;
  /** Explanatory note; present only in stub responses. */
  note?: string;
}

// ── Unvested ──────────────────────────────────────────────────────────────────

/**
 * Unvested amount as returned by GET /api/vesting/unvested/:id.
 *
 * Maps to the contract's get_unvested_amount read-only view.
 *
 * stub branch: unvested is "0", note is present.
 */
export interface UnvestedAmount {
  id: number;
  contractId: string;
  /** Still-unvested token amount as an i128 string. */
  unvested: string;
  /** Explanatory note; present only in stub responses. */
  note?: string;
}

// ── Paginated schedules ───────────────────────────────────────────────────────

/**
 * A page of schedule summaries as returned by GET /api/vesting/schedules.
 *
 * Maps to the contract's get_schedules_paginated read-only view.
 * Default limit is 50; limit must not exceed 50.
 *
 * stub branch: items is [], note is present.
 */
export interface SchedulesPage {
  contractId: string;
  /** Starting index of this page. */
  offset: number;
  /** Page size requested (1–50). */
  limit: number;
  items: VestingSchedule[];
  /** Explanatory note; present only in stub responses. */
  note?: string;
}

// ── API response wrappers ─────────────────────────────────────────────────────

export interface ApiSuccess<T> {
  success: true;
  data: T;
}

export interface ApiError {
  success?: false;
  error: string;
  code: string;
}

export type VestingScheduleResponse = ApiSuccess<VestingSchedule>;
export type VestingProgressResponse = ApiSuccess<VestingProgress>;
export type UnvestedAmountResponse = ApiSuccess<UnvestedAmount>;
export type SchedulesPageResponse = ApiSuccess<SchedulesPage>;

// ── Claim ─────────────────────────────────────────────────────────────────────

export interface ClaimRequestBody {
  contractId?: string;
  /** Positive integer schedule ID. */
  scheduleId: number;
  beneficiary: string;
  /**
   * Optional caller public key.  When present and live contract configuration
   * exists, the response includes unsignedTransactionXdr.
   */
  sourceAccount?: string;
}

export interface ClaimResponseData {
  scheduleId: number;
  beneficiary: string;
  contractId: string;
  /**
   * Base64-encoded unsigned Soroban transaction XDR.
   * Present only when sourceAccount was supplied and live config exists.
   */
  unsignedTransactionXdr?: string;
}

export type ClaimResponse = ApiSuccess<ClaimResponseData>;
