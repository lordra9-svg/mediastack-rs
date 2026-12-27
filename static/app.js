(() => {
  'use strict';

  const root = document.getElementById('app');
  const AUTH_STATUS_TIMEOUT_MS = 15000;
  const state = {
    authenticated: false,
    setupRequired: false,
    authRevision: 0,
    sessionId: null,
    view: 'dashboard',
    library: { kind: '', query: '' },
    search: { query: '', limit: '50' },
  };
  let dashboardGeneration = 0;
  let libraryGeneration = 0;
  let searchGeneration = 0;
  let authGeneration = 0;
  let authSuccessGeneration = 0;
  let authAttemptGeneration = 0;
  let authStatusGeneration = 0;
  let authStatusLatest = null;
  let activeRequestsPanel = null;
  let syncRequestId = 0;
  let syncPending = false;
  let syncOutcome = null;
  let syncView = null;

  function resetSyncState() {
    syncRequestId += 1;
    syncPending = false;
    syncOutcome = null;
    syncView = null;
  }

  function beginAuthTransition() {
    authGeneration += 1;
    resetSyncState();
    return authGeneration;
  }

  function h(tag, props = {}, ...children) {
    const node = document.createElement(tag);
    for (const [key, value] of Object.entries(props || {})) {
      if (key === 'class') node.className = value;
      else if (key === 'text') node.textContent = value;
      else if (key === 'dataset') Object.assign(node.dataset, value);
      else if (key.startsWith('on') && typeof value === 'function') node.addEventListener(key.slice(2).toLowerCase(), value);
      else if (value === true) node.setAttribute(key, '');
      else if (value !== false && value !== null && value !== undefined) node.setAttribute(key, String(value));
    }
    for (const child of children.flat(Infinity)) {
      if (child === null || child === undefined || child === false) continue;
      node.append(child instanceof Node ? child : document.createTextNode(String(child)));
    }
    return node;
  }

  async function request(path, method = 'GET', body = null, timeoutMs = 0) {
    const generation = authGeneration;
    const options = { method, credentials: 'same-origin', headers: {} };
    if (body !== null) {
      options.headers['content-type'] = 'application/json';
      options.body = JSON.stringify(body);
    }
    let timer = null;
    if (timeoutMs > 0) {
      const controller = new AbortController();
      options.signal = controller.signal;
      timer = setTimeout(() => controller.abort(), timeoutMs);
    }
    let response;
    let text;
    try {
      response = await fetch(path, options);
      text = await response.text();
    } catch (error) {
      if (options.signal && options.signal.aborted) throw new Error('Request timed out.');
      throw error;
    } finally {
      if (timer !== null) clearTimeout(timer);
    }
    let data = null;
    if (text) {
      try { data = JSON.parse(text); } catch { data = text; }
    }
    if (!response.ok) {
      if (response.status === 401 && !path.startsWith('/api/v1/auth/') && generation === authGeneration) {
        const nextGeneration = beginAuthTransition();
        let status = null;
        let statusError = null;
        try {
          status = await refreshAuthStatus(nextGeneration);
        } catch (error) {
          statusError = error;
        }
        if (nextGeneration === authGeneration) {
          if (status && status.authenticated) {
            state.authenticated = true;
            renderShell();
          } else if (status) {
            state.authenticated = false;
            renderAuth();
          } else {
            renderAuthStatusError(statusError || new Error('Request failed.'));
          }
        }
      }
      let message = 'Request failed';
      if (Array.isArray(data)) {
        message = data.map((item) => {
          const property = item && item.propertyName ? item.propertyName + ': ' : '';
          return property + ((item && item.errorMessage) || JSON.stringify(item));
        }).join('; ');
      } else if (data && typeof data === 'object' && data.message) {
        message = data.message;
      } else if (typeof data === 'string' && data) {
        message = data;
      }
      const requestError = new Error(response.status + ': ' + message);
      requestError.status = response.status;
      throw requestError;
    }
    return data;
  }

  function normalizeSessionId(value) {
    return typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : null;
  }

  function fetchAuthStatus() {
    return request('/api/v1/auth/status', 'GET', null, AUTH_STATUS_TIMEOUT_MS);
  }

  function authStatusDeadlineError() {
    const error = new Error('Request timed out.');
    error.name = 'AuthStatusDeadline';
    return error;
  }

  function withDeadline(promise, deadline) {
    let timer = null;
    const expired = new Promise((_, reject) => {
      timer = setTimeout(() => reject(authStatusDeadlineError()), Math.max(0, deadline - Date.now()));
    });
    return Promise.race([promise, expired]).finally(() => clearTimeout(timer));
  }

  async function refreshAuthStatus(expectedGeneration = null) {
    const deadline = Date.now() + AUTH_STATUS_TIMEOUT_MS;
    let sequence = ++authStatusGeneration;
    let entry = { sequence, pending: fetchAuthStatus(), settled: false };
    authStatusLatest = entry;
    while (true) {
      let status = null;
      let error = null;
      try {
        status = await withDeadline(entry.pending, deadline);
      } catch (failure) {
        error = failure;
      }
      if (error && error.name === 'AuthStatusDeadline') throw error;
      entry.settled = true;
      if (sequence === authStatusGeneration) {
        if (error) throw error;
        if (expectedGeneration !== null && expectedGeneration !== authGeneration) return status;
        state.setupRequired = Boolean(status.setupRequired);
        state.authRevision = Number(status.authRevision || 0);
        state.sessionId = normalizeSessionId(status.sessionId);
        return status;
      }
      const latest = authStatusLatest;
      if (latest.settled) {
        if (Date.now() >= deadline) throw authStatusDeadlineError();
        sequence = ++authStatusGeneration;
        entry = { sequence, pending: fetchAuthStatus(), settled: false };
        authStatusLatest = entry;
        continue;
      }
      sequence = latest.sequence;
      entry = latest;
    }
  }

  async function requireVersionedMutations() {
    const status = await request('/api/v1/system/status');
    if (status.versionedMutations !== true) {
      throw new Error('Server no longer supports optimistic version checks (it may have been rolled back). Reload the panel before making changes.');
    }
    return status;
  }

  async function requireLibraryItemMutations() {
    const status = await requireVersionedMutations();
    if (status.libraryItemMutations !== true) {
      throw new Error('Server no longer supports library item updates (it may have been rolled back). Reload the panel before making changes.');
    }
  }

  async function authStillCurrent(generation, revision, expectedSessionId = null) {
    if (generation !== authGeneration) return false;
    const status = await refreshAuthStatus(generation);
    if (generation !== authGeneration) return false;
    const statusRevision = Number(status.authRevision || 0);
    if (!status.authenticated) {
      if (statusRevision === state.authRevision) {
        beginAuthTransition();
        state.authenticated = false;
        state.setupRequired = Boolean(status.setupRequired);
        renderAuth();
      }
      return false;
    }
    if (expectedSessionId !== null && normalizeSessionId(status.sessionId) !== expectedSessionId) return false;
    return statusRevision === revision;
  }

  function safeHttpUrl(value) {
    if (typeof value !== 'string' || !value) return null;
    try {
      const url = new URL(value);
      return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
    } catch {
      return null;
    }
  }

  function formatBytes(value) {
    if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) return '';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let size = value;
    let unit = 0;
    while (size >= 1024 && unit < units.length - 1) { size /= 1024; unit += 1; }
    return size.toFixed(unit === 0 ? 0 : 1) + ' ' + units[unit];
  }

  function renderError(message) {
    return h('div', { class: 'error', role: 'alert' }, message);
  }

  function renderAuthStatusError(error) {
    activeRequestsPanel = null;
    const retry = h('button', {
      class: 'primary', type: 'button',
      onclick: () => {
        retry.disabled = true;
        boot().finally(() => { retry.disabled = false; });
      },
    }, 'Retry');
    replace(h('div', { class: 'app-shell' },
      transportWarning(),
      h('div', { class: 'panel auth-wrap' },
        h('h1', {}, 'Media', h('span', {}, 'Stack')),
        renderError('Could not confirm your session: ' + error.message),
        retry
      )
    ));
  }

  function isInsecureRemote() {
    if (window.location.protocol === 'https:') return false;
    const host = window.location.hostname;
    return !(host === 'localhost' || host === '127.0.0.1' || host === '::1' || host === '[::1]');
  }

  function transportWarning() {
    if (!isInsecureRemote()) return null;
    return h('div', { class: 'error', role: 'alert' },
      'This panel is served over plain HTTP. Sign-in credentials, session cookies, and service API keys can be observed on the network. Use HTTPS before entering credentials.');
  }

  function replace(node) {
    root.replaceChildren(node);
  }

  function renderInsecureTransport() {
    activeRequestsPanel = null;
    replace(h('div', { class: 'app-shell' },
      transportWarning(),
      h('div', { class: 'panel auth-wrap' },
        h('h1', {}, 'Media', h('span', {}, 'Stack')),
        h('p', { class: 'muted' }, 'The panel is disabled over plain HTTP on a non-loopback host to protect credentials and sessions. Open MediaStack over HTTPS or from localhost.'),
        h('button', { class: 'primary', type: 'button', onclick: () => window.location.reload() }, 'Retry')
      )
    ));
  }

  async function boot() {
    if (isInsecureRemote()) {
      renderInsecureTransport();
      return;
    }
    const generation = authGeneration;
    try {
      const status = await fetchAuthStatus();
      if (generation !== authGeneration) return;
      state.setupRequired = Boolean(status.setupRequired);
      state.authenticated = Boolean(status.authenticated);
      state.authRevision = Number(status.authRevision || 0);
      state.sessionId = normalizeSessionId(status.sessionId);
      beginAuthTransition();
      if (!state.authenticated) renderAuth();
      else renderShell();
    } catch (error) {
      if (generation === authGeneration) renderAuthStatusError(error);
    }
  }

  function renderSigningOut() {
    activeRequestsPanel = null;
    replace(h('div', { class: 'app-shell' },
      transportWarning(),
      h('div', { class: 'panel auth-wrap' },
        h('h1', {}, 'Media', h('span', {}, 'Stack')),
        h('p', { class: 'muted', role: 'status' }, 'Signing out…')
      )
    ));
  }

  function renderAuth(initialError = null) {
    activeRequestsPanel = null;
    if (isInsecureRemote()) {
      renderInsecureTransport();
      return;
    }
    const isSetup = state.setupRequired;
    const message = h('div');
    if (initialError) message.replaceChildren(renderError(initialError));
    const username = h('input', { id: 'auth-username', autocomplete: 'username', required: true });
    const password = h('input', { id: 'auth-password', type: 'password', autocomplete: isSetup ? 'new-password' : 'current-password', required: true });
    const submitButton = h('button', { class: 'primary', type: 'submit' }, isSetup ? 'Create admin account' : 'Sign in');
    let authPending = false;
    const form = h('form', {
      onsubmit: async (event) => {
        event.preventDefault();
        if (authPending) return;
        authPending = true;
        submitButton.disabled = true;
        message.replaceChildren();
        const generation = authGeneration;
        authAttemptGeneration += 1;
        try {
          await request(isSetup ? '/api/v1/auth/setup' : '/api/v1/auth/login', 'POST', {
            username: username.value,
            password: password.value,
            authRevision: state.authRevision,
          });
          if (generation !== authGeneration) return;
          beginAuthTransition();
          authSuccessGeneration += 1;
          state.authenticated = true;
          state.setupRequired = false;
          renderShell();
        } catch (error) {
          if (generation === authGeneration) {
            if (error.message.startsWith('409:')) {
              try { await refreshAuthStatus(generation); } catch { /* keep the last known auth revision */ }
            }
            if (generation === authGeneration) {
              if (error.message.startsWith('409:') && isSetup !== state.setupRequired) renderAuth(error.message);
              else message.replaceChildren(renderError(error.message));
            }
          }
        } finally {
          authPending = false;
          submitButton.disabled = false;
        }
      },
    },
      h('div', { class: 'field' }, h('label', { for: 'auth-username' }, 'Username'), username),
      h('div', { class: 'field' }, h('label', { for: 'auth-password' }, isSetup ? 'Create password' : 'Password'), password),
      submitButton,
      message
    );

    replace(h('div', { class: 'app-shell' },
      transportWarning(),
      h('div', { class: 'panel auth-wrap' },
        h('h1', {}, 'Media', h('span', {}, 'Stack')),
        h('p', { class: 'muted' }, isSetup ? 'First-run setup for your unified Rust *arr control plane.' : 'Sign in to manage your media services.'),
        form
      )
    ));
  }

  function renderShell() {
    const views = [
      ['dashboard', 'Dashboard'],
      ['library', 'Library'],
      ['requests', 'Requests'],
      ['search', 'Search'],
      ['services', 'Services'],
    ];
    const nav = h('nav', { class: 'nav' }, views.map(([id, label]) =>
      h('button', {
        class: state.view === id ? 'active' : '',
        type: 'button',
        onclick: () => { state.view = id; renderShell(); },
      }, label)
    ));
    const shellMessage = h('div');
    const logoutButton = h('button', {
      class: 'ghost', type: 'button',
      onclick: async () => {
        const requestGeneration = authGeneration;
        const requestSuccessGeneration = authSuccessGeneration;
        const requestAttemptGeneration = authAttemptGeneration;
        logoutButton.disabled = true;
        shellMessage.replaceChildren();
        try {
          await request('/api/v1/auth/logout', 'POST', {});
        } catch (error) {
          if (requestGeneration === authGeneration && requestSuccessGeneration === authSuccessGeneration) {
            logoutButton.disabled = false;
            shellMessage.replaceChildren(renderError(
              'Sign out failed; your session may still be active. Retry sign out. ' + error.message));
          }
          return;
        }
        if (requestSuccessGeneration !== authSuccessGeneration || requestAttemptGeneration !== authAttemptGeneration) return;
        renderSigningOut();
        const generation = beginAuthTransition();
        let status = null;
        let statusError = null;
        try {
          status = await refreshAuthStatus(generation);
        } catch (error) {
          statusError = error;
        }
        if (generation !== authGeneration) return;
        if (status && status.authenticated) {
          state.authenticated = true;
          renderShell();
        } else if (status) {
          state.authenticated = false;
          state.setupRequired = false;
          renderAuth();
        } else {
          renderAuthStatusError(statusError || new Error('Request failed.'));
        }
      },
    }, 'Sign out');
    const content = h('main', { id: 'view' });
    replace(h('div', { class: 'app-shell' },
      transportWarning(),
      h('header', { class: 'topbar' },
        h('div', { class: 'brand' }, 'Media', h('span', {}, 'Stack')),
        nav,
        logoutButton
      ),
      shellMessage,
      h('section', { class: 'panel' }, content)
    ));
    renderView(content);
  }

  function renderView(content) {
    activeRequestsPanel = null;
    syncView = null;
    content.replaceChildren(h('p', { class: 'muted' }, 'Loading…'));
    if (state.view === 'dashboard') loadDashboard(content);
    else if (state.view === 'library') loadLibrary(content);
    else if (state.view === 'requests') loadRequests(content);
    else if (state.view === 'search') loadSearch(content);
    else loadServices(content);
  }

  function sectionHead(title, ...actions) {
    return h('div', { class: 'section-head' }, h('h2', {}, title), h('div', { class: 'row' }, actions));
  }

  function renderSyncEntries(entries) {
    if (entries.length === 0) {
      return h('div', { class: 'empty' }, 'No enabled Prowlarr services.');
    }
    return h('div', { class: 'list' }, entries.map((entry) => {
      if (entry.error) {
        return h('article', { class: 'card' },
          h('div', { class: 'card-head' }, h('span', { class: 'card-title' }, entry.serviceName)),
          renderError(entry.error)
        );
      }
      const result = entry.result || {};
      const failed = Number(result.failed || 0);
      return h('article', { class: 'card' },
        h('div', { class: 'card-head' },
          h('span', { class: 'card-title' }, entry.serviceName),
          h('span', { class: 'badge ' + (failed > 0 ? 'warn' : 'good') }, failed > 0 ? 'Partial' : 'Synced')
        ),
        h('div', { class: 'meta muted' },
          'Added ' + Number(result.added || 0)
          + ' · Updated ' + Number(result.updated || 0)
          + ' · Removed ' + Number(result.removed || 0)
          + ' · Skipped ' + Number(result.skipped || 0)
          + ' · Failed ' + failed)
      );
    }));
  }

  function updateSyncView() {
    if (!syncView) return;
    const { button, results } = syncView;
    button.disabled = syncPending;
    if (syncPending) {
      results.replaceChildren(h('p', { class: 'muted' }, 'Syncing Prowlarr application indexers…'));
    } else if (syncOutcome && syncOutcome.error !== undefined) {
      results.replaceChildren(renderError(syncOutcome.error));
    } else if (syncOutcome) {
      results.replaceChildren(renderSyncEntries(syncOutcome.entries));
    } else {
      results.replaceChildren();
    }
  }

  async function loadDashboard(content) {
    const generation = ++dashboardGeneration;
    try {
      const entries = await request('/api/v1/status');
      if (generation !== dashboardGeneration) return;
      const body = entries.length === 0
        ? h('div', { class: 'empty' }, 'No enabled services yet. Add one in Services.')
        : h('div', { class: 'grid' }, entries.map((entry) => {
            const healthy = Boolean(entry.healthy);
            return h('article', { class: 'card' },
              h('div', { class: 'card-head' },
                h('span', { class: 'card-title' }, entry.name),
                h('span', { class: 'badge ' + (healthy ? 'good' : 'bad') }, healthy ? 'Healthy' : 'Unhealthy')
              ),
              h('div', { class: 'meta muted' }, entry.kind),
              h('dl', { class: 'kv' },
                healthy ? [
                  h('dt', {}, 'App'), h('dd', {}, entry.appName || ''),
                  h('dt', {}, 'Version'), h('dd', {}, entry.version || ''),
                  h('dt', {}, 'Migration'), h('dd', {}, entry.migrationVersion ?? ''),
                ] : [h('dt', {}, 'Error'), h('dd', {}, entry.error || 'Unknown error')]
              )
            );
          }));
      const syncResults = h('div');
      const syncButton = h('button', {
        class: 'ghost small', type: 'button',
        onclick: async () => {
          if (syncPending) return;
          const requestId = ++syncRequestId;
          const generation = authGeneration;
          syncPending = true;
          syncOutcome = null;
          updateSyncView();
          try {
            const entries = await request('/api/v1/sync', 'POST', {});
            if (requestId !== syncRequestId || generation !== authGeneration) return;
            syncOutcome = { entries };
          } catch (error) {
            if (requestId !== syncRequestId || generation !== authGeneration) return;
            syncOutcome = { error: error.message };
          } finally {
            if (requestId === syncRequestId) {
              syncPending = false;
              updateSyncView();
            }
          }
        },
      }, 'Sync indexers');
      syncView = { button: syncButton, results: syncResults };
      content.replaceChildren(
        sectionHead('Service health', syncButton, h('button', {
          class: 'ghost small', type: 'button', onclick: () => loadDashboard(content),
        }, 'Refresh')),
        syncResults,
        body
      );
      updateSyncView();
    } catch (error) {
      if (generation !== dashboardGeneration) return;
      const retryButton = h('button', {
        class: 'ghost small', type: 'button', onclick: () => loadDashboard(content),
      }, 'Refresh');
      if (syncView) {
        content.replaceChildren(
          sectionHead('Service health', syncView.button, retryButton),
          renderError(error.message),
          syncView.results
        );
        updateSyncView();
      } else {
        content.replaceChildren(
          sectionHead('Service health', retryButton),
          renderError(error.message)
        );
      }
    }
  }

  function loadLibrary(content) {
    const kind = h('select', { id: 'library-kind' }, [
      ['', 'All library types'], ['radarr', 'Movies (Radarr)'], ['sonarr', 'Series (Sonarr)'],
      ['lidarr', 'Music (Lidarr)'], ['readarr', 'Books (Readarr)'],
    ].map(([value, label]) => h('option', { value, selected: state.library.kind === value }, label)));
    const query = h('input', { id: 'library-query', placeholder: 'Filter titles…', value: state.library.query });
    const results = h('div');
    const detail = h('div');
    let detailToken = 0;

    const closeDetail = () => {
      detailToken += 1;
      detail.replaceChildren();
    };

    const renderDetail = (item, feedback = null, detailSessionId = state.sessionId) => {
      const capturedSession = normalizeSessionId(detailSessionId);
      const canToggle = typeof item.monitored === 'boolean';
      const monitored = h('input', { id: 'library-detail-monitored', type: 'checkbox' });
      monitored.checked = item.monitored === true;
      monitored.disabled = !canToggle;
      const saveButton = h('button', { class: 'primary small', type: 'submit', disabled: !canToggle }, 'Save');
      const message = h('div');
      if (feedback) message.append(feedback);
      const title = item.title + (item.year ? ' (' + item.year + ')' : '');
      const rows = [
        h('dt', {}, 'Service'), h('dd', {}, item.serviceName + ' (' + item.kind + ')'),
        h('dt', {}, 'Remote id'), h('dd', {}, String(item.remoteId)),
      ];
      if (item.year) rows.push(h('dt', {}, 'Year'), h('dd', {}, String(item.year)));
      if (item.status) rows.push(h('dt', {}, 'Status'), h('dd', {}, item.status));
      if (item.path) rows.push(h('dt', {}, 'Path'), h('dd', {}, item.path));

      let saving = false;
      const form = h('form', {
        onsubmit: async (event) => {
          event.preventDefault();
          if (saving || !canToggle) return;
          saving = true;
          saveButton.disabled = true;
          message.replaceChildren();
          const generation = authGeneration;
          const revision = state.authRevision;
          let expectedSession = capturedSession;
          const token = detailToken;
          try {
            await requireLibraryItemMutations();
            if (token !== detailToken || generation !== authGeneration) return;
            const sessionCurrent = expectedSession === null
              ? await authStillCurrent(generation, revision)
              : await authStillCurrent(generation, revision, expectedSession);
            if (!sessionCurrent) {
              if (token === detailToken && generation === authGeneration) {
                await openDetail(item.serviceId, item.remoteId,
                  renderError('Browser session changed; loaded the latest details.'));
              }
              return;
            }
            if (token !== detailToken || generation !== authGeneration) return;
            if (expectedSession === null) {
              if (state.sessionId === null) {
                throw new Error('Browser session is not ready; reload the detail before saving.');
              }
              await openDetail(item.serviceId, item.remoteId,
                renderError('Browser session confirmed; loaded the latest details.'));
              return;
            }
            if (state.sessionId !== expectedSession) {
              await openDetail(item.serviceId, item.remoteId,
                renderError('Browser session changed; loaded the latest details.'));
              return;
            }
            const updated = await request('/api/v1/library/' + item.serviceId + '/' + item.remoteId, 'PUT', {
              version: item.serviceVersion,
              monitored: monitored.checked,
              sessionId: expectedSession,
            });
            if (generation !== authGeneration) return;
            if (results.isConnected) load();
            if (token !== detailToken) return;
            renderDetail(updated, h('div', { class: 'success' }, 'Monitored state updated.'), expectedSession);
          } catch (error) {
            if (token === detailToken && generation === authGeneration) {
              if (error.status === 409 || error.status === 404) {
                await openDetail(item.serviceId, item.remoteId, renderError('Item changed; loaded the latest details.'));
              } else {
                message.replaceChildren(renderError(error.message));
              }
            }
          } finally {
            saving = false;
            if (token === detailToken && saveButton.isConnected) saveButton.disabled = !canToggle;
          }
        },
      },
        h('div', { class: 'field' },
          h('label', { class: 'checkbox-row', for: 'library-detail-monitored' }, monitored, 'Monitored')
        ),
        canToggle ? null : h('div', { class: 'meta muted' }, 'This service did not report a monitored state.'),
        h('div', { class: 'row' }, saveButton),
        message
      );

      detail.replaceChildren(h('article', { class: 'card detail-panel' },
        h('div', { class: 'card-head' },
          h('span', { class: 'card-title' }, title),
          h('button', { class: 'ghost small', type: 'button', onclick: closeDetail }, 'Close')
        ),
        h('dl', { class: 'kv' }, rows),
        h('div', { class: 'spacer' }),
        item.overview
          ? h('p', {}, item.overview)
          : h('p', { class: 'muted' }, 'No overview reported.'),
        form
      ));
    };

    const openDetail = async (serviceId, remoteId, feedback = null) => {
      const token = ++detailToken;
      const generation = authGeneration;
      let detailSessionId = state.sessionId;
      detail.replaceChildren(h('article', { class: 'card detail-panel' },
        h('p', { class: 'muted' }, 'Loading item details…')
      ));
      try {
        const item = await request('/api/v1/library/' + serviceId + '/' + remoteId);
        if (token !== detailToken || generation !== authGeneration) return;
        if (detailSessionId === null) {
          try {
            await refreshAuthStatus(generation);
          } catch {
            /* the save flow will require a confirmed session */
          }
          if (token !== detailToken || generation !== authGeneration) return;
          detailSessionId = state.sessionId;
        }
        renderDetail(item, feedback, detailSessionId);
      } catch (error) {
        if (token !== detailToken || generation !== authGeneration) return;
        detail.replaceChildren(h('article', { class: 'card detail-panel' },
          h('div', { class: 'card-head' },
            h('span', { class: 'card-title' }, 'Item details'),
            h('button', { class: 'ghost small', type: 'button', onclick: closeDetail }, 'Close')
          ),
          renderError(error.message)
        ));
      }
    };

    const load = async () => {
      const generation = ++libraryGeneration;
      state.library.kind = kind.value;
      state.library.query = query.value;
      results.replaceChildren(h('p', { class: 'muted' }, 'Loading library…'));
      try {
        const params = new URLSearchParams();
        if (kind.value) params.set('kind', kind.value);
        if (query.value.trim()) params.set('query', query.value.trim());
        const suffix = params.toString() ? '?' + params.toString() : '';
        const payload = await request('/api/v1/library' + suffix);
        if (generation !== libraryGeneration) return;
        const groups = payload.groups || [];
        if (groups.length === 0) {
          results.replaceChildren(h('div', { class: 'empty' }, payload.groupsTruncated
            ? 'Library groups were omitted because the response budget was exhausted.'
            : 'No enabled library services matched.'));
          return;
        }
        const cards = groups.map((group) => {
          const children = [
            h('div', { class: 'card-head' },
              h('span', { class: 'card-title' }, group.serviceName),
              h('span', { class: 'row' }, [
                h('span', { class: 'badge' }, group.kind),
                group.truncated ? h('span', { class: 'badge warn' }, 'Truncated') : null,
              ])
            ),
          ];
          if (group.error) children.push(renderError(group.error));
          if (group.items.length === 0 && !group.error) children.push(h('div', { class: 'muted' }, 'No items.'));
          for (const item of group.items) {
            children.push(h('article', { class: 'list-item' },
              h('h3', {}, item.title + (item.year ? ' (' + item.year + ')' : '')),
              h('div', { class: 'meta' }, [
                item.monitored === true ? 'Monitored' : item.monitored === false ? 'Unmonitored' : '',
                item.path ? ' · ' + item.path : '',
              ].join('')),
              h('div', { class: 'actions' },
                h('button', {
                  class: 'ghost small', type: 'button',
                  onclick: () => openDetail(item.serviceId, item.remoteId),
                }, 'Details')
              )
            ));
          }
          return h('article', { class: 'card' }, children);
        });
        if (payload.groupsTruncated) {
          cards.unshift(h('div', { class: 'muted' }, 'Some service groups were omitted because the response budget was exhausted.'));
        }
        results.replaceChildren(h('div', { class: 'list' }, cards));
      } catch (error) {
        if (generation !== libraryGeneration) return;
        results.replaceChildren(renderError(error.message));
      }
    };
    const form = h('form', {
      class: 'toolbar',
      onsubmit: (event) => { event.preventDefault(); load(); },
    },
      h('div', { class: 'field' }, h('label', { for: 'library-kind' }, 'Type'), kind),
      h('div', { class: 'field grow' }, h('label', { for: 'library-query' }, 'Title filter'), query),
      h('button', { class: 'primary', type: 'submit' }, 'Load')
    );
    content.replaceChildren(sectionHead('Unified library'), form, detail, results);
    load();
  }

  function loadSearch(content) {
    const query = h('input', { id: 'search-query', placeholder: 'Search releases…', value: state.search.query, required: true });
    const limit = h('input', { id: 'search-limit', class: 'limit-input', type: 'number', min: '1', max: '1000', value: state.search.limit });
    const results = h('div');
    const run = async () => {
      const generation = ++searchGeneration;
      state.search.query = query.value.trim();
      state.search.limit = limit.value;
      results.replaceChildren(h('p', { class: 'muted' }, 'Searching Prowlarr services…'));
      try {
        const params = new URLSearchParams({ query: query.value.trim(), limit: limit.value || '50' });
        const items = await request('/api/v1/search?' + params.toString());
        if (generation !== searchGeneration) return;
        if (items.length === 0) {
          results.replaceChildren(h('div', { class: 'empty' }, 'No results.'));
          return;
        }
        results.replaceChildren(h('div', { class: 'list' }, items.map((item) => {
          const release = item.release || {};
          const meta = [
            item.serviceName,
            release.indexer,
            formatBytes(release.size),
            release.publishDate,
          ].filter(Boolean).join(' · ');
          const link = safeHttpUrl(release.downloadUrl || release.infoUrl);
          return h('article', { class: 'list-item' },
            h('h3', {}, release.title || release.guid || 'Untitled release'),
            h('div', { class: 'meta' }, meta),
            link ? h('div', { class: 'actions' }, h('a', { href: link, target: '_blank', rel: 'noopener noreferrer' }, 'Open')) : null
          );
        })));
      } catch (error) {
        if (generation !== searchGeneration) return;
        results.replaceChildren(renderError(error.message));
      }
    };
    const form = h('form', {
      class: 'toolbar',
      onsubmit: (event) => { event.preventDefault(); run(); },
    },
      h('div', { class: 'field grow' }, h('label', { for: 'search-query' }, 'Release query'), query),
      h('div', { class: 'field' }, h('label', { for: 'search-limit' }, 'Limit'), limit),
      h('button', { class: 'primary', type: 'submit' }, 'Search')
    );
    content.replaceChildren(sectionHead('Release search'), form, results);
    if (state.search.query) run();
  }

  function loadRequests(content) {
    const panel = {};
    activeRequestsPanel = panel;
    const list = h('div');
    const message = h('div');
    const formMessage = h('div');
    const kind = h('select', { id: 'request-kind' }, [
      ['radarr', 'Movie (Radarr)'], ['sonarr', 'Series (Sonarr)'],
      ['lidarr', 'Music (Lidarr)'], ['readarr', 'Book (Readarr)'],
    ].map(([value, label]) => h('option', { value }, label)));
    const title = h('input', { id: 'request-title', placeholder: 'Title', required: true, maxlength: '200' });
    const year = h('input', { id: 'request-year', type: 'number', min: '1800', max: '3000', placeholder: 'Optional' });
    const service = h('select', { id: 'request-service' });
    const remoteId = h('input', { id: 'request-remote-id', type: 'number', min: '1', placeholder: 'Optional' });
    const status = h('select', { id: 'request-status' }, [
      ['wanted', 'Wanted'], ['requested', 'Requested'], ['available', 'Available'],
    ].map(([value, label]) => h('option', { value }, label)));
    const note = h('textarea', { id: 'request-note', rows: '2', maxlength: '500', placeholder: 'Optional note' });
    const submitButton = h('button', { class: 'primary', type: 'submit' }, 'Add request');
    const cancelButton = h('button', {
      class: 'ghost', type: 'button', hidden: true,
      onclick: () => resetForm(),
    }, 'Cancel');
    let services = [];
    let editingId = null;
    let editingVersion = null;
    let formSession = 0;
    let panelRevision = state.authRevision;
    let panelSessionId = null;
    let panelHistoryId = null;
    let panelEpoch = 0;
    let refreshGeneration = 0;
    let formLocked = true;
    let submitting = false;

    const panelCurrent = () => activeRequestsPanel === panel;
    const stillActive = (generation, epoch) =>
      generation === authGeneration && epoch === panelEpoch && panelCurrent();

    const syncFormControls = () => {
      for (const control of [kind, title, year, service, remoteId, status, note]) {
        control.disabled = formLocked;
      }
      submitButton.disabled = formLocked || submitting;
      cancelButton.disabled = formLocked;
    };
    const setFormLocked = (locked) => {
      formLocked = locked;
      syncFormControls();
    };

    const updateServiceOptions = () => {
      const current = service.value;
      const matching = services.filter((item) => item.kind === kind.value);
      service.replaceChildren(
        h('option', { value: '' }, 'No linked service'),
        ...matching.map((item) => h('option', { value: String(item.id) }, item.name + ' (' + item.kind + ')'))
      );
      service.value = matching.some((item) => String(item.id) === current) ? current : '';
    };
    kind.addEventListener('change', updateServiceOptions);
    updateServiceOptions();

    const parseRemoteId = (raw) => {
      const value = raw.trim();
      if (!value) return undefined;
      if (!/^[0-9]+$/.test(value)) throw new Error('Remote id must be a positive integer.');
      const parsed = Number(value);
      if (!Number.isSafeInteger(parsed) || parsed <= 0) {
        throw new Error('Remote id must be a positive integer up to 9007199254740991.');
      }
      return parsed;
    };

    const payload = () => {
      if (!panelHistoryId || panelSessionId === null) {
        throw new Error('Request queue is still loading; try again.');
      }
      const data = {
        historyId: panelHistoryId,
        sessionId: panelSessionId,
        kind: kind.value,
        title: title.value.trim(),
        status: status.value,
      };
      if (year.value.trim()) data.year = Number(year.value);
      if (service.value) data.serviceId = Number(service.value);
      const remote = parseRemoteId(remoteId.value);
      if (remote !== undefined) data.remoteId = remote;
      const trimmedNote = note.value.trim();
      if (trimmedNote) data.note = trimmedNote;
      if (editingId !== null && editingVersion !== null) data.version = editingVersion;
      return data;
    };

    const resetForm = () => {
      formSession += 1;
      editingId = null;
      editingVersion = null;
      kind.value = 'radarr';
      title.value = '';
      year.value = '';
      remoteId.value = '';
      status.value = 'wanted';
      note.value = '';
      updateServiceOptions();
      submitButton.textContent = 'Add request';
      cancelButton.hidden = true;
      formMessage.replaceChildren();
    };

    const startEdit = (item) => {
      if (item.remoteId !== null && item.remoteId !== undefined
        && (!Number.isSafeInteger(item.remoteId) || item.remoteId <= 0)) {
        formMessage.replaceChildren(renderError(
          'This request has a remote id that cannot be represented safely in the browser; unlink or edit it through the API before editing here.'));
        form.scrollIntoView({ behavior: 'smooth', block: 'start' });
        return;
      }
      formSession += 1;
      editingId = item.id;
      editingVersion = item.version;
      kind.value = item.kind;
      title.value = item.title;
      year.value = item.year === null || item.year === undefined ? '' : String(item.year);
      remoteId.value = item.remoteId === null || item.remoteId === undefined ? '' : String(item.remoteId);
      status.value = item.status;
      note.value = item.note || '';
      updateServiceOptions();
      const linkedId = item.serviceId === null || item.serviceId === undefined ? '' : String(item.serviceId);
      if (linkedId && !services.some((entry) => String(entry.id) === linkedId)) {
        service.append(h('option', { value: linkedId }, 'Service #' + linkedId + ' (not in list)'));
      }
      service.value = linkedId;
      submitButton.textContent = 'Save changes';
      cancelButton.hidden = false;
      formMessage.replaceChildren();
      form.scrollIntoView({ behavior: 'smooth', block: 'start' });
    };

    const renderList = (items) => {
      if (items.length === 0) {
        list.replaceChildren(h('div', { class: 'empty' }, 'No requests yet. Add a title to start the watchlist.'));
        return;
      }
      list.replaceChildren(h('div', { class: 'list' }, items.map((item) => {
        const linked = item.serviceId === null || item.serviceId === undefined
          ? 'No linked service'
          : ((services.find((entry) => entry.id === item.serviceId) || {}).name || 'Service #' + item.serviceId);
        const statusClass = item.status === 'available' ? 'good' : item.status === 'requested' ? '' : 'warn';
        const remoteMeta = item.remoteId === null || item.remoteId === undefined
          ? null
          : Number.isSafeInteger(item.remoteId) && item.remoteId > 0
            ? 'remote id ' + item.remoteId
            : 'remote id unavailable (unsafe integer)';
        const meta = [
          item.year ? String(item.year) : null,
          linked,
          remoteMeta,
        ].filter(Boolean).join(' · ');
        const actions = [
          h('button', { class: 'ghost small', type: 'button', onclick: () => startEdit(item) }, 'Edit'),
        ];
        if (item.status !== 'available') {
          actions.push(h('button', {
            class: 'ghost small', type: 'button',
            onclick: async () => {
              const generation = authGeneration;
              const epoch = panelEpoch;
              const history = panelHistoryId;
              const expectedSession = panelSessionId;
              message.replaceChildren();
              try {
                if (!history || expectedSession === null) {
                  throw new Error('Request queue is still loading; try again.');
                }
                if (item.remoteId !== null && item.remoteId !== undefined
                  && (!Number.isSafeInteger(item.remoteId) || item.remoteId <= 0)) {
                  throw new Error('This request has a remote id that cannot be represented safely in the browser; update its status through the API.');
                }
                await requireVersionedMutations();
                if (!stillActive(generation, epoch)) return;
                if (!(await ensurePanelSession(generation, epoch))) return;
                if (!stillActive(generation, epoch) || panelHistoryId !== history
                  || panelSessionId !== expectedSession) return;
                await request('/api/v1/request/' + item.id, 'PUT', {
                  historyId: history,
                  sessionId: expectedSession,
                  version: item.version,
                  kind: item.kind,
                  title: item.title,
                  year: item.year,
                  serviceId: item.serviceId,
                  remoteId: item.remoteId,
                  status: item.status === 'wanted' ? 'requested' : 'available',
                  note: item.note,
                });
                if (!stillActive(generation, epoch)) return;
                await refresh();
              } catch (error) {
                if (stillActive(generation, epoch)) message.replaceChildren(renderError(error.message));
              }
            },
          }, item.status === 'wanted' ? 'Mark requested' : 'Mark available'));
        }
        actions.push(h('button', {
          class: 'danger small', type: 'button',
          onclick: async () => {
            if (!confirm('Delete request for ' + item.title + '?')) return;
            const generation = authGeneration;
            const epoch = panelEpoch;
            const history = panelHistoryId;
            const expectedSession = panelSessionId;
            message.replaceChildren();
            try {
              if (!history || expectedSession === null) {
                throw new Error('Request queue is still loading; try again.');
              }
              await requireVersionedMutations();
              if (!stillActive(generation, epoch)) return;
              if (!(await ensurePanelSession(generation, epoch))) return;
              if (!stillActive(generation, epoch) || panelHistoryId !== history
                || panelSessionId !== expectedSession) return;
              const params = new URLSearchParams();
              if (item.version !== undefined) params.set('version', item.version);
              params.set('historyId', history);
              params.set('sessionId', expectedSession);
              await request('/api/v1/request/' + item.id + '?' + params.toString(), 'DELETE');
              if (!stillActive(generation, epoch)) return;
              if (editingId === item.id) resetForm();
              await refresh();
            } catch (error) {
              if (stillActive(generation, epoch)) message.replaceChildren(renderError(error.message));
            }
          },
        }, 'Delete'));
        return h('article', { class: 'list-item' },
          h('div', { class: 'card-head' },
            h('h3', {}, item.title + (item.year ? ' (' + item.year + ')' : '')),
            h('span', { class: 'row' }, [
              h('span', { class: 'badge' }, item.kind),
              h('span', { class: 'badge ' + statusClass }, item.status),
            ])
          ),
          h('div', { class: 'meta' }, meta),
          item.note ? h('div', { class: 'meta' }, 'Note: ' + item.note) : null,
          h('div', { class: 'actions' }, actions)
        );
      })));
    };

    const invalidateForAuthChange = () => {
      panelEpoch += 1;
      panelRevision = state.authRevision;
      panelSessionId = null;
      setFormLocked(true);
      resetForm();
      message.replaceChildren(renderError('Your session changed in another tab; the request panel was reloaded.'));
      list.replaceChildren(h('p', { class: 'muted' }, 'Reloading requests…'));
      refresh();
    };

    const ensurePanelSession = async (generation, epoch) => {
      if (!stillActive(generation, epoch)) return false;
      if (!(await authStillCurrent(generation, panelRevision, panelSessionId))) {
        if (generation === authGeneration && epoch === panelEpoch && panelCurrent()
          && state.authenticated
          && (state.authRevision !== panelRevision || state.sessionId !== panelSessionId)) {
          invalidateForAuthChange();
        }
        return false;
      }
      return stillActive(generation, epoch)
        && state.authRevision === panelRevision && state.sessionId === panelSessionId;
    };

    const refresh = async () => {
      if (!panelCurrent()) return;
      const generation = ++refreshGeneration;
      const revision = panelRevision;
      try {
        const [queue, serviceList] = await Promise.all([
          request('/api/v1/request'),
          request('/api/v1/service'),
        ]);
        if (!panelCurrent() || generation !== refreshGeneration) return;
        if (state.authRevision !== revision) {
          invalidateForAuthChange();
          return;
        }
        const historyId = queue && typeof queue.historyId === 'string' ? queue.historyId : '';
        if (!historyId) {
          list.replaceChildren(renderError('Request queue response is missing its history id.'));
          return;
        }
        const sessionId = normalizeSessionId(queue.sessionId);
        if (sessionId === null) {
          list.replaceChildren(renderError('Request queue response is missing its session id.'));
          return;
        }
        const historyChanged = panelHistoryId !== null && panelHistoryId !== historyId;
        const sessionChanged = panelSessionId !== null && panelSessionId !== sessionId;
        panelHistoryId = historyId;
        panelSessionId = sessionId;
        services = serviceList;
        updateServiceOptions();
        if (historyChanged || sessionChanged) {
          panelEpoch += 1;
          resetForm();
          const reason = sessionChanged && historyChanged
            ? 'The browser session and request queue history changed'
            : sessionChanged
              ? 'Your browser session changed'
              : 'The request queue history changed';
          message.replaceChildren(renderError(reason + '; the list was reloaded.'));
        }
        setFormLocked(false);
        renderList(Array.isArray(queue.requests) ? queue.requests : []);
      } catch (error) {
        if (!panelCurrent() || generation !== refreshGeneration) return;
        list.replaceChildren(renderError(error.message));
      }
    };

    const form = h('form', {
      onsubmit: async (event) => {
        event.preventDefault();
        const session = formSession;
        const editing = editingId;
        const generation = authGeneration;
        const epoch = panelEpoch;
        formMessage.replaceChildren();
        submitting = true;
        syncFormControls();
        try {
          const submitted = payload();
          await requireVersionedMutations();
          if (formSession !== session || !stillActive(generation, epoch)) return;
          if (!(await ensurePanelSession(generation, epoch))) return;
          if (formSession !== session || !stillActive(generation, epoch)) return;
          if (panelHistoryId !== submitted.historyId || panelSessionId !== submitted.sessionId) return;
          if (editing !== null) {
            await request('/api/v1/request/' + editing, 'PUT', submitted);
          } else {
            await request('/api/v1/request', 'POST', submitted);
          }
          if (!stillActive(generation, epoch)) return;
          if (formSession === session) resetForm();
          await refresh();
        } catch (error) {
          if (formSession === session && stillActive(generation, epoch)) {
            formMessage.replaceChildren(renderError(error.message));
          }
        } finally {
          submitting = false;
          syncFormControls();
        }
      },
    },
      h('div', { class: 'grid' },
        h('div', { class: 'field' }, h('label', { for: 'request-kind' }, 'Kind'), kind),
        h('div', { class: 'field' }, h('label', { for: 'request-title' }, 'Title'), title),
        h('div', { class: 'field' }, h('label', { for: 'request-year' }, 'Year'), year),
        h('div', { class: 'field' }, h('label', { for: 'request-service' }, 'Service'), service),
        h('div', { class: 'field' }, h('label', { for: 'request-remote-id' }, 'Remote id'), remoteId),
        h('div', { class: 'field' }, h('label', { for: 'request-status' }, 'Status'), status),
        h('div', { class: 'field' }, h('label', { for: 'request-note' }, 'Note'), note)
      ),
      h('div', { class: 'row' }, submitButton, cancelButton),
      formMessage
    );

    setFormLocked(true);
    content.replaceChildren(
      sectionHead('Requests & watchlist', h('button', {
        class: 'ghost small', type: 'button', onclick: () => refresh(),
      }, 'Refresh')),
      form,
      h('div', { class: 'spacer' }),
      message,
      list
    );
    refresh();
  }

  function loadServices(content) {
    if (isInsecureRemote()) {
      content.replaceChildren(
        sectionHead('Managed services'),
        transportWarning(),
        h('p', { class: 'muted' }, 'Service management is disabled over plain HTTP on a non-loopback host. Open MediaStack over HTTPS or from localhost.')
      );
      return;
    }
    const list = h('div');
    const message = h('div');
    const name = h('input', { id: 'service-name', placeholder: 'Radarr', required: true });
    const kind = h('select', { id: 'service-kind' }, [
      ['radarr', 'Radarr'], ['sonarr', 'Sonarr'], ['lidarr', 'Lidarr'], ['readarr', 'Readarr'], ['prowlarr', 'Prowlarr'],
    ].map(([value, label]) => h('option', { value }, label)));
    const baseUrl = h('input', { id: 'service-base-url', placeholder: 'http://127.0.0.1:7878', required: true });
    const apiKey = h('input', { id: 'service-api-key', type: 'password', placeholder: 'Service API key', required: true, autocomplete: 'off' });
    const priority = h('input', { id: 'service-priority', type: 'number', value: '0' });
    const submitButton = h('button', { class: 'primary', type: 'submit' }, 'Add service');
    const cancelButton = h('button', {
      class: 'ghost', type: 'button', hidden: true,
      onclick: () => resetForm(),
    }, 'Cancel');
    let editingId = null;
    let editingVersion = null;
    let formSession = 0;
    let refreshGeneration = 0;

    const payload = () => {
      const data = {
        name: name.value.trim(), kind: kind.value, baseUrl: baseUrl.value.trim(),
        priority: Number(priority.value || 0),
      };
      if (editingId !== null && editingVersion !== null) data.version = editingVersion;
      const key = apiKey.value.trim();
      if (key) data.apiKey = key;
      return data;
    };

    const testPayload = () => {
      const data = payload();
      if (editingId !== null) data.id = editingId;
      return data;
    };

    const resetForm = () => {
      formSession += 1;
      editingId = null;
      editingVersion = null;
      name.value = '';
      kind.value = 'radarr';
      baseUrl.value = '';
      apiKey.value = '';
      apiKey.placeholder = 'Service API key';
      apiKey.required = true;
      priority.value = '0';
      submitButton.textContent = 'Add service';
      cancelButton.hidden = true;
      message.replaceChildren();
    };

    const startEdit = (service) => {
      formSession += 1;
      editingId = service.id;
      editingVersion = service.version;
      name.value = service.name;
      kind.value = service.kind;
      baseUrl.value = service.baseUrl;
      apiKey.value = '';
      apiKey.placeholder = 'Leave blank to keep existing key';
      apiKey.required = false;
      priority.value = String(service.priority);
      submitButton.textContent = 'Save changes';
      cancelButton.hidden = false;
      message.replaceChildren();
      form.scrollIntoView({ behavior: 'smooth', block: 'start' });
    };

    const refresh = async () => {
      const generation = ++refreshGeneration;
      try {
        const services = await request('/api/v1/service');
        if (generation !== refreshGeneration) return;
        if (services.length === 0) {
          list.replaceChildren(h('div', { class: 'empty' }, 'No services registered.'));
          return;
        }
        list.replaceChildren(h('div', { class: 'list' }, services.map((service) =>
          h('article', { class: 'list-item' },
            h('div', { class: 'card-head' },
              h('h3', {}, service.name),
              h('span', { class: 'row' }, [
                h('span', { class: 'badge' }, service.kind),
                h('span', { class: 'badge ' + (service.enable ? 'good' : 'warn') }, service.enable ? 'Enabled' : 'Disabled'),
              ])
            ),
            h('div', { class: 'meta' }, service.baseUrl + ' · priority ' + service.priority + ' · key ' + service.apiKey),
            h('div', { class: 'actions' },
              h('button', {
                class: 'ghost small', type: 'button',
                onclick: () => startEdit(service),
              }, 'Edit'),
              h('button', {
                class: 'ghost small', type: 'button',
                onclick: async () => {
                  const generation = authGeneration;
                  const revision = state.authRevision;
                  try {
                    await requireVersionedMutations();
                    if (!(await authStillCurrent(generation, revision))) return;
                    await request('/api/v1/service/' + service.id, 'PUT', { enable: !service.enable, version: service.version });
                    if (generation !== authGeneration) return;
                    await refresh();
                  } catch (error) {
                    if (generation === authGeneration) message.replaceChildren(renderError(error.message));
                  }
                },
              }, service.enable ? 'Disable' : 'Enable'),
              h('button', {
                class: 'danger small', type: 'button',
                onclick: async () => {
                  if (!confirm('Delete ' + service.name + '?')) return;
                  const generation = authGeneration;
                  const revision = state.authRevision;
                  try {
                    await requireVersionedMutations();
                    if (!(await authStillCurrent(generation, revision))) return;
                    const suffix = service.version === undefined
                      ? ''
                      : '?version=' + encodeURIComponent(service.version);
                    await request('/api/v1/service/' + service.id + suffix, 'DELETE');
                    if (generation !== authGeneration) return;
                    if (editingId === service.id) resetForm();
                    await refresh();
                  } catch (error) {
                    if (generation === authGeneration) message.replaceChildren(renderError(error.message));
                  }
                },
              }, 'Delete')
            )
          )
        )));
      } catch (error) {
        if (generation !== refreshGeneration) return;
        list.replaceChildren(renderError(error.message));
      }
    };

    const testButton = h('button', {
      class: 'ghost', type: 'button',
      onclick: async () => {
        message.replaceChildren();
        const data = testPayload();
        if (editingId === null && !data.apiKey) {
          message.replaceChildren(renderError('Enter the API key to test the connection.'));
          return;
        }
        const session = formSession;
        const submitted = JSON.stringify(data);
        testButton.disabled = true;
        try {
          const result = await request('/api/v1/service/test', 'POST', data);
          if (formSession !== session || JSON.stringify(testPayload()) !== submitted) return;
          message.replaceChildren(h('div', { class: 'success' },
            'Connection successful' + (result.appName ? ': ' + result.appName : '') + (result.version ? ' ' + result.version : '')));
        } catch (error) {
          if (formSession !== session || JSON.stringify(testPayload()) !== submitted) return;
          message.replaceChildren(renderError(error.message));
        } finally {
          testButton.disabled = false;
        }
      },
    }, 'Test connection');

    for (const control of [name, kind, baseUrl, apiKey, priority]) {
      control.addEventListener('input', () => message.replaceChildren());
      control.addEventListener('change', () => message.replaceChildren());
    }

    const form = h('form', {
      onsubmit: async (event) => {
        event.preventDefault();
        const session = formSession;
        const editing = editingId;
        const submitted = payload();
        const generation = authGeneration;
        const revision = state.authRevision;
        message.replaceChildren();
        submitButton.disabled = true;
        try {
          await requireVersionedMutations();
          if (formSession !== session || generation !== authGeneration) return;
          if (!(await authStillCurrent(generation, revision))) return;
          if (formSession !== session || generation !== authGeneration) return;
          if (editing !== null) {
            await request('/api/v1/service/' + editing, 'PUT', submitted);
          } else {
            await request('/api/v1/service', 'POST', submitted);
          }
          if (generation !== authGeneration) return;
          if (formSession === session) resetForm();
          await refresh();
        } catch (error) {
          if (formSession === session && generation === authGeneration) {
            message.replaceChildren(renderError(error.message));
          }
        } finally {
          submitButton.disabled = false;
        }
      },
    },
      h('div', { class: 'grid' },
        h('div', { class: 'field' }, h('label', { for: 'service-name' }, 'Name'), name),
        h('div', { class: 'field' }, h('label', { for: 'service-kind' }, 'Kind'), kind),
        h('div', { class: 'field' }, h('label', { for: 'service-base-url' }, 'Base URL'), baseUrl),
        h('div', { class: 'field' }, h('label', { for: 'service-api-key' }, 'API key'), apiKey),
        h('div', { class: 'field' }, h('label', { for: 'service-priority' }, 'Priority'), priority)
      ),
      h('div', { class: 'row' },
        submitButton,
        cancelButton,
        testButton
      ),
      message
    );

    content.replaceChildren(sectionHead('Managed services'), form, h('div', { class: 'spacer' }), list);
    refresh();
  }

  boot();
})();
