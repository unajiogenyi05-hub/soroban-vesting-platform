'use strict';

// ── Config ────────────────────────────────────────────────────────────────────
const API_BASE = window.location.hostname === 'localhost' || window.location.hostname === '127.0.0.1'
  ? 'http://localhost:3001/api'
  : '/api';

// ── State ─────────────────────────────────────────────────────────────────────
const state = {
  vestingContractId: '',
  tokenContractId: '',
  multisigContractId: '',
};

// ── Utils ─────────────────────────────────────────────────────────────────────

/**
 * Shared status-message element for user-visible error/success messages.
 * Uses textContent (not innerHTML) to prevent XSS.
 */
function showError(message) {
  const el = document.getElementById('status-message');
  if (!el) return;
  el.textContent = message;
  el.className = 'status-message status-message--error';
}

function showSuccess(message) {
  const el = document.getElementById('status-message');
  if (!el) return;
  el.textContent = message;
  el.className = 'status-message status-message--success';
}

function clearStatusMessage() {
  const el = document.getElementById('status-message');
  if (!el) return;
  el.textContent = '';
  el.className = 'status-message';
}

/**
 * Fetch wrapper that always returns { ok, data, error }.
 */
async function apiFetch(path, options = {}) {
  try {
    const res = await fetch(`${API_BASE}${path}`, {
      headers: { 'Content-Type': 'application/json' },
      ...options,
    });
    const json = await res.json();
    return { ok: res.ok, data: json.data, error: json.error };
  } catch (err) {
    return { ok: false, data: null, error: err.message };
  }
}

/**
 * Show a toast notification.
 */
function showToast(message, type = 'info') {
  const container = document.getElementById('toastContainer');
  const toast = document.createElement('div');
  toast.className = `toast toast--${type}`;
  toast.textContent = message;
  toast.setAttribute('role', 'alert');
  container.appendChild(toast);
  setTimeout(() => {
    toast.style.opacity = '0';
    toast.style.transform = 'translateY(16px)';
    toast.style.transition = 'all 0.3s ease';
    setTimeout(() => toast.remove(), 320);
  }, 3500);
}

// ── Input validation ──────────────────────────────────────────────────────────

/**
 * Validate a Stellar Ed25519 public key.
 * A valid key is exactly 56 characters, starts with 'G', and uses the
 * base-32 alphabet (A-Z and 2-7).
 * @param {string} addr
 * @returns {boolean}
 */
function validateAddress(addr) {
  return /^G[A-Z2-7]{55}$/.test(addr);
}

/**
 * Validate that a value is a positive finite number.
 * @param {string|number} val
 * @returns {boolean}
 */
function validateAmount(val) {
  const n = Number(val);
  return Number.isFinite(n) && n > 0;
}

/**
 * Show result in a form result div.
 */
function showResult(id, message, type = 'success') {
  const el = document.getElementById(id);
  if (!el) return;
  el.textContent = message;
  el.className = `form-result ${type}`;
}

/**
 * Clear a result div.
 */
function clearResult(id) {
  const el = document.getElementById(id);
  if (el) { el.textContent = ''; el.className = 'form-result'; }
}

function showError(message) {
  const el = document.getElementById('status-message');
  if (!el) return;
  el.textContent = message;
  el.className = 'status-message error';
}

function showSuccess(message) {
  const el = document.getElementById('status-message');
  if (!el) return;
  el.textContent = message;
  el.className = 'status-message success';
}

function clearStatusMessage() {
  const el = document.getElementById('status-message');
  if (el) { el.textContent = ''; el.className = 'status-message'; }
}

/**
 * Build a URL with query params, skipping empty/null values and encoding the rest.
 */
function buildUrl(path, params) {
  const query = Object.entries(params)
    .filter(([, v]) => v !== '' && v != null)
    .map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`)
    .join('&');
  return query ? `${path}?${query}` : path;
}

// ── Tab navigation ────────────────────────────────────────────────────────────

function activateTab(btn) {
  const tab = btn.dataset.tab;
  document.querySelectorAll('.nav-btn').forEach((b) => {
    b.classList.remove('active');
    b.setAttribute('aria-selected', 'false');
    b.setAttribute('tabindex', '-1');
  });
  btn.classList.add('active');
  btn.setAttribute('aria-selected', 'true');
  btn.setAttribute('tabindex', '0');
  document.querySelectorAll('.tab-panel').forEach((panel) => {
    panel.classList.toggle('hidden', panel.id !== `tab-${tab}`);
  });
}

document.querySelectorAll('.nav-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    activateTab(btn);
    btn.focus();
  });
});

document.querySelector('[role="tablist"]')?.addEventListener('keydown', (e) => {
  const tabs = Array.from(document.querySelectorAll('.nav-btn'));
  const idx = tabs.indexOf(document.activeElement);
  if (idx === -1) return;
  let next = idx;
  if (e.key === 'ArrowRight') { next = (idx + 1) % tabs.length; }
  else if (e.key === 'ArrowLeft') { next = (idx - 1 + tabs.length) % tabs.length; }
  else if (e.key === 'Home') { next = 0; }
  else if (e.key === 'End') { next = tabs.length - 1; }
  else { return; }
  e.preventDefault();
  activateTab(tabs[next]);
  tabs[next].focus();
});

// ── Health check ──────────────────────────────────────────────────────────────

async function checkApiHealth() {
  const dot = document.getElementById('apiStatusDot');
  const text = document.getElementById('apiStatusText');
  const statApi = document.getElementById('statApi');

  const { ok, data } = await apiFetch('/health');
  if (ok) {
    dot.className = 'status-dot ok';
    text.textContent = `Connected (${data?.network || 'testnet'})`;
    if (statApi) statApi.textContent = '✓ Online';
  } else {
    dot.className = 'status-dot error';
    text.textContent = 'API offline';
    if (statApi) statApi.textContent = '✗ Offline';
  }
}

// ── Dashboard ─────────────────────────────────────────────────────────────────

async function loadDashboardStats() {
  const [vestCount, tokenInfo, propCount] = await Promise.all([
    apiFetch(buildUrl('/vesting/count', { contractId: state.vestingContractId })),
    apiFetch(buildUrl('/token/info', { contractId: state.tokenContractId })),
    apiFetch(buildUrl('/multisig/count', { contractId: state.multisigContractId })),
  ]);

  const statSchedules = document.getElementById('statSchedules');
  const statSupply    = document.getElementById('statSupply');
  const statProposals = document.getElementById('statProposals');

  if (statSchedules) statSchedules.textContent = vestCount.ok ? vestCount.data?.count ?? '0' : '—';
  if (statSupply)    statSupply.textContent    = tokenInfo.ok  ? tokenInfo.data?.totalSupply ?? '0' : '—';
  if (statProposals) statProposals.textContent = propCount.ok  ? propCount.data?.count ?? '0' : '—';
}

// Save addresses
document.getElementById('saveAddresses')?.addEventListener('click', () => {
  state.vestingContractId  = document.getElementById('vestingContractId').value.trim();
  state.tokenContractId    = document.getElementById('tokenContractId').value.trim();
  state.multisigContractId = document.getElementById('multisigContractId').value.trim();
  loadDashboardStats();
  showToast('Contract addresses saved', 'info');
});

// ── Vesting tab ───────────────────────────────────────────────────────────────

document.getElementById('createScheduleForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('createScheduleResult');

  const from         = document.getElementById('cs-from').value.trim();
  const beneficiary  = document.getElementById('cs-beneficiary').value.trim();
  const tokenAddress = document.getElementById('cs-token').value.trim();
  const totalAmount  = document.getElementById('cs-amount').value;
  const totalDuration = document.getElementById('cs-duration').value;

  if (!validateAddress(from)) {
    showResult('createScheduleResult', '✗ Funder address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  if (!validateAddress(beneficiary)) {
    showResult('createScheduleResult', '✗ Beneficiary address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  if (!validateAmount(totalAmount)) {
    showResult('createScheduleResult', '✗ Total amount must be a positive number', 'error');
    return;
  }
  if (!validateAmount(totalDuration)) {
    showResult('createScheduleResult', '✗ Total duration must be a positive number', 'error');
    return;
  }

  const body = {
    contractId:    state.vestingContractId,
    from,
    beneficiary,
    tokenAddress,
    totalAmount:   Number(totalAmount),
    cliffDuration: Number(document.getElementById('cs-cliff').value),
    totalDuration: Number(totalDuration),
  };

  const { ok, data, error } = await apiFetch('/vesting/schedule', {
    method: 'POST',
    body: JSON.stringify(body),
  });

  if (ok) {
    showResult('createScheduleResult', `✓ ${data?.message || 'Schedule queued'}`, 'success');
    showToast('Schedule creation queued', 'success');
  } else {
    showResult('createScheduleResult', `✗ ${error || 'Request failed'}`, 'error');
    showToast(error || 'Request failed', 'error');
  }
});

document.getElementById('checkClaimableBtn')?.addEventListener('click', async () => {
  clearResult('claimResult');
  const id = document.getElementById('claim-id').value.trim();
  if (!id) { showResult('claimResult', '✗ Enter a schedule ID', 'error'); return; }

  const { ok, data, error } = await apiFetch(
    buildUrl('/vesting/claimable/' + encodeURIComponent(id), { contractId: state.vestingContractId })
  );
  if (ok) {
    showResult('claimResult', `Claimable: ${data?.claimableAmount ?? 0} tokens`, 'success');
  } else {
    showResult('claimResult', `✗ ${error}`, 'error');
  }
});

document.getElementById('claimForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('claimResult');

  const beneficiary = document.getElementById('claim-beneficiary').value.trim();
  if (!validateAddress(beneficiary)) {
    showResult('claimResult', '✗ Beneficiary address is not a valid Stellar public key (G…)', 'error');
    return;
  }

  const { ok, data, error } = await apiFetch('/vesting/claim', {
    method: 'POST',
    body: JSON.stringify({
      contractId:  state.vestingContractId,
      scheduleId:  Number(document.getElementById('claim-id').value),
      beneficiary,
    }),
  });

  if (ok) {
    showResult('claimResult', `✓ ${data?.message || 'Claim queued'}`, 'success');
    showToast('Claim transaction ready', 'success');
  } else {
    showResult('claimResult', `✗ ${error}`, 'error');
  }
});

document.getElementById('revokeForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('revokeResult');

  const recipient = document.getElementById('revoke-recipient').value.trim();
  if (!validateAddress(recipient)) {
    showResult('revokeResult', '✗ Return recipient address is not a valid Stellar public key (G…)', 'error');
    return;
  }

  const { ok, data, error } = await apiFetch('/vesting/revoke', {
    method: 'POST',
    body: JSON.stringify({
      contractId: state.vestingContractId,
      scheduleId: Number(document.getElementById('revoke-id').value),
      recipient,
    }),
  });

  if (ok) {
    showResult('revokeResult', `✓ ${data?.message || 'Revoke queued'}`, 'success');
    showToast('Revoke transaction ready', 'success');
  } else {
    showResult('revokeResult', `✗ ${error}`, 'error');
  }
});

// ── Token tab ─────────────────────────────────────────────────────────────────

document.getElementById('loadTokenInfoBtn')?.addEventListener('click', async () => {
  const grid = document.getElementById('tokenInfoGrid');
  if (!grid) return;
  if (!ok) { showError(error || 'Failed to load token info'); return; }

  // Build child elements safely (no innerHTML) to prevent XSS
  const items = [
    ['Name',    data?.name        ?? '—'],
    ['Symbol',  data?.symbol      ?? '—'],
    ['Decimals',data?.decimals    ?? '—'],
    ['Supply',  data?.totalSupply ?? '—'],
  ];
  grid.textContent = '';
  items.forEach(([k, v]) => {
    const item = document.createElement('div');
    item.className = 'info-item';
    const keySpan = document.createElement('span');
    keySpan.className = 'info-item__key';
    keySpan.textContent = k;
    const valSpan = document.createElement('span');
    valSpan.className = 'info-item__value';
    valSpan.textContent = v;
    item.appendChild(keySpan);
    item.appendChild(valSpan);
    grid.appendChild(item);
  });
});

document.getElementById('balanceForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('balanceResult');
  const addr = document.getElementById('bal-addr').value.trim();
  if (!validateAddress(addr)) {
    showResult('balanceResult', '✗ Address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  const { ok, data, error } = await apiFetch(
    buildUrl('/token/balance/' + encodeURIComponent(addr), { contractId: state.tokenContractId })
  );
  if (ok) {
    showResult('balanceResult', `Balance: ${data?.balance ?? 0}`, 'success');
  } else {
    showResult('balanceResult', `✗ ${error}`, 'error');
  }
});

document.getElementById('mintForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('mintResult');
  const to     = document.getElementById('mint-to').value.trim();
  const amount = document.getElementById('mint-amount').value;
  if (!validateAddress(to)) {
    showResult('mintResult', '✗ To address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  if (!validateAmount(amount)) {
    showResult('mintResult', '✗ Amount must be a positive number', 'error');
    return;
  }
  const { ok, data, error } = await apiFetch('/token/mint', {
    method: 'POST',
    body: JSON.stringify({
      contractId: state.tokenContractId,
      to,
      amount:     Number(amount),
    }),
  });
  if (ok) {
    showResult('mintResult', `✓ ${data?.message || 'Mint queued'}`, 'success');
    showToast('Mint transaction ready', 'success');
  } else {
    showResult('mintResult', `✗ ${error}`, 'error');
  }
});

document.getElementById('transferForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('transferResult');
  const from   = document.getElementById('tf-from').value.trim();
  const to     = document.getElementById('tf-to').value.trim();
  const amount = document.getElementById('tf-amount').value;
  if (!validateAddress(from)) {
    showResult('transferResult', '✗ From address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  if (!validateAddress(to)) {
    showResult('transferResult', '✗ To address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  if (!validateAmount(amount)) {
    showResult('transferResult', '✗ Amount must be a positive number', 'error');
    return;
  }
  const { ok, data, error } = await apiFetch('/token/transfer', {
    method: 'POST',
    body: JSON.stringify({
      contractId: state.tokenContractId,
      from,
      to,
      amount:     Number(amount),
    }),
  });
  if (ok) {
    showResult('transferResult', `✓ ${data?.message || 'Transfer queued'}`, 'success');
    showToast('Transfer transaction ready', 'success');
  } else {
    showResult('transferResult', `✗ ${error}`, 'error');
  }
});

// ── Multisig tab ──────────────────────────────────────────────────────────────

document.getElementById('submitProposalForm')?.addEventListener('submit', async (e) => {
  e.preventDefault();
  clearResult('proposalResult');
  const proposer = document.getElementById('prop-proposer').value.trim();
  if (!validateAddress(proposer)) {
    showResult('proposalResult', '✗ Proposer address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  const { ok, data, error } = await apiFetch('/multisig/proposal', {
    method: 'POST',
    body: JSON.stringify({
      contractId:  state.multisigContractId,
      proposer,
      description: document.getElementById('prop-desc').value.trim(),
    }),
  });
  if (ok) {
    showResult('proposalResult', `✓ ${data?.message || 'Proposal queued'}`, 'success');
    showToast('Proposal submitted', 'success');
  } else {
    showResult('proposalResult', `✗ ${error}`, 'error');
  }
});

async function multisigAction(endpoint, extraBody) {
  clearResult('confirmResult');
  const proposalId = Number(document.getElementById('conf-id').value);
  const owner      = document.getElementById('conf-owner').value.trim();
  if (!proposalId || !owner) {
    showResult('confirmResult', '✗ Enter proposal ID and owner address', 'error');
    return;
  }
  if (!validateAddress(owner)) {
    showResult('confirmResult', '✗ Owner address is not a valid Stellar public key (G…)', 'error');
    return;
  }
  const { ok, data, error } = await apiFetch(`/multisig/${endpoint}`, {
    method: 'POST',
    body: JSON.stringify({ contractId: state.multisigContractId, proposalId, owner, ...extraBody }),
  });
  if (ok) {
    showResult('confirmResult', `✓ ${data?.message || 'Done'}`, 'success');
    showToast(`${endpoint} successful`, 'success');
  } else {
    showResult('confirmResult', `✗ ${error}`, 'error');
  }
}

document.getElementById('confirmBtn')?.addEventListener('click', () => multisigAction('confirm'));
document.getElementById('revokeConfirmBtn')?.addEventListener('click', () => multisigAction('revoke-confirm'));
document.getElementById('executeBtn')?.addEventListener('click', async () => {
  clearResult('confirmResult');
  const proposalId = Number(document.getElementById('conf-id').value);
  if (!proposalId) { showResult('confirmResult', '✗ Enter proposal ID', 'error'); return; }
  const { ok, data, error } = await apiFetch('/multisig/execute', {
    method: 'POST',
    body: JSON.stringify({ contractId: state.multisigContractId, proposalId }),
  });
  if (ok) {
    showResult('confirmResult', `✓ ${data?.message || 'Execute queued'}`, 'success');
    showToast('Execute transaction ready', 'success');
  } else {
    showResult('confirmResult', `✗ ${error}`, 'error');
  }
});

document.getElementById('loadOwnersBtn')?.addEventListener('click', async () => {
  const list = document.getElementById('ownersList');
  if (!list) return;
  if (!ok) {
    showError(error || 'Failed to load owners');
    return;
  }
  const owners = data?.owners || [];
  list.textContent = '';
  if (!owners.length) {
    const li = document.createElement('li');
    li.textContent = 'No owners found (set MULTISIG_CONTRACT_ID)';
    list.appendChild(li);
    return;
  }
  owners.forEach((o) => {
    const li = document.createElement('li');
    li.textContent = o;
    list.appendChild(li);
  });
});

// ── Init ──────────────────────────────────────────────────────────────────────

(async function init() {
  await checkApiHealth();
  await loadDashboardStats();
  // Re-check health every 30s
  setInterval(checkApiHealth, 30_000);
})();
