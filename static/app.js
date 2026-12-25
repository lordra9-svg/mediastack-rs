(() => {
  'use strict';

  const root = document.getElementById('app');
  const state = {
    authenticated: false,
    setupRequired: false,
    view: 'dashboard',
    library: { kind: '', query: '' },
    search: { query: '', limit: '50' },
  };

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

  async function request(path, method = 'GET', body = null) {
    const options = { method, credentials: 'same-origin', headers: {} };
    if (body !== null) {
      options.headers['content-type'] = 'application/json';
      options.body = JSON.stringify(body);
    }
    const response = await fetch(path, options);
    const text = await response.text();
    let data = null;
    if (text) {
      try { data = JSON.parse(text); } catch { data = text; }
    }
    if (!response.ok) {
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
      throw new Error(response.status + ': ' + message);
    }
    return data;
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

  function replace(node) {
    root.replaceChildren(node);
  }

  async function boot() {
    try {
      const status = await request('/api/v1/auth/status');
      state.setupRequired = Boolean(status.setupRequired);
      state.authenticated = Boolean(status.authenticated);
      if (!state.authenticated) renderAuth();
      else renderShell();
    } catch (error) {
      replace(h('div', { class: 'app-shell' }, h('div', { class: 'panel auth-wrap' }, renderError(error.message))));
    }
  }

  function renderAuth() {
    const isSetup = state.setupRequired;
    const message = h('div');
    const username = h('input', { id: 'auth-username', autocomplete: 'username', required: true });
    const password = h('input', { id: 'auth-password', type: 'password', autocomplete: isSetup ? 'new-password' : 'current-password', required: true });
    const form = h('form', {
      onsubmit: async (event) => {
        event.preventDefault();
        message.replaceChildren();
        try {
          await request(isSetup ? '/api/v1/auth/setup' : '/api/v1/auth/login', 'POST', {
            username: username.value,
            password: password.value,
          });
          state.authenticated = true;
          state.setupRequired = false;
          renderShell();
        } catch (error) {
          message.replaceChildren(renderError(error.message));
        }
      },
    },
      h('div', { class: 'field' }, h('label', { for: 'auth-username' }, 'Username'), username),
      h('div', { class: 'field' }, h('label', { for: 'auth-password' }, isSetup ? 'Create password' : 'Password'), password),
      h('button', { class: 'primary', type: 'submit' }, isSetup ? 'Create admin account' : 'Sign in'),
      message
    );

    replace(h('div', { class: 'app-shell' },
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
    const content = h('main', { id: 'view' });
    replace(h('div', { class: 'app-shell' },
      h('header', { class: 'topbar' },
        h('div', { class: 'brand' }, 'Media', h('span', {}, 'Stack')),
        nav,
        h('button', {
          class: 'ghost', type: 'button',
          onclick: async () => {
            try { await request('/api/v1/auth/logout', 'POST', {}); } catch {}
            state.authenticated = false;
            renderAuth();
          },
        }, 'Sign out')
      ),
      h('section', { class: 'panel' }, content)
    ));
    renderView(content);
  }

  function renderView(content) {
    content.replaceChildren(h('p', { class: 'muted' }, 'Loading…'));
    if (state.view === 'dashboard') loadDashboard(content);
    else if (state.view === 'library') loadLibrary(content);
    else if (state.view === 'search') loadSearch(content);
    else loadServices(content);
  }

  function sectionHead(title, ...actions) {
    return h('div', { class: 'section-head' }, h('h2', {}, title), h('div', { class: 'row' }, actions));
  }

  async function loadDashboard(content) {
    try {
      const entries = await request('/api/v1/status');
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
      content.replaceChildren(
        sectionHead('Service health', h('button', {
          class: 'ghost small', type: 'button', onclick: () => loadDashboard(content),
        }, 'Refresh')),
        body
      );
    } catch (error) {
      content.replaceChildren(sectionHead('Service health'), renderError(error.message));
    }
  }

  function loadLibrary(content) {
    const kind = h('select', {}, [
      ['', 'All library types'], ['radarr', 'Movies (Radarr)'], ['sonarr', 'Series (Sonarr)'],
      ['lidarr', 'Music (Lidarr)'], ['readarr', 'Books (Readarr)'],
    ].map(([value, label]) => h('option', { value, selected: state.library.kind === value }, label)));
    const query = h('input', { placeholder: 'Filter titles…', value: state.library.query });
    const results = h('div');
    const load = async () => {
      state.library.kind = kind.value;
      state.library.query = query.value;
      results.replaceChildren(h('p', { class: 'muted' }, 'Loading library…'));
      try {
        const params = new URLSearchParams();
        if (kind.value) params.set('kind', kind.value);
        if (query.value.trim()) params.set('query', query.value.trim());
        const suffix = params.toString() ? '?' + params.toString() : '';
        const payload = await request('/api/v1/library' + suffix);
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
              ].join(''))
            ));
          }
          return h('article', { class: 'card' }, children);
        });
        if (payload.groupsTruncated) {
          cards.unshift(h('div', { class: 'muted' }, 'Some service groups were omitted because the response budget was exhausted.'));
        }
        results.replaceChildren(h('div', { class: 'list' }, cards));
      } catch (error) {
        results.replaceChildren(renderError(error.message));
      }
    };
    const form = h('form', {
      class: 'toolbar',
      onsubmit: (event) => { event.preventDefault(); load(); },
    },
      h('div', { class: 'field' }, h('label', {}, 'Type'), kind),
      h('div', { class: 'field', style: 'flex:1' }, h('label', {}, 'Title filter'), query),
      h('button', { class: 'primary', type: 'submit' }, 'Load')
    );
    content.replaceChildren(sectionHead('Unified library'), form, results);
    load();
  }

  function loadSearch(content) {
    const query = h('input', { placeholder: 'Search releases…', value: state.search.query, required: true });
    const limit = h('input', { type: 'number', min: '1', max: '1000', value: state.search.limit, style: 'width:100px' });
    const results = h('div');
    const run = async () => {
      state.search.query = query.value.trim();
      state.search.limit = limit.value;
      results.replaceChildren(h('p', { class: 'muted' }, 'Searching Prowlarr services…'));
      try {
        const params = new URLSearchParams({ query: query.value.trim(), limit: limit.value || '50' });
        const items = await request('/api/v1/search?' + params.toString());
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
        results.replaceChildren(renderError(error.message));
      }
    };
    const form = h('form', {
      class: 'toolbar',
      onsubmit: (event) => { event.preventDefault(); run(); },
    },
      h('div', { class: 'field', style: 'flex:1' }, h('label', {}, 'Release query'), query),
      h('div', { class: 'field' }, h('label', {}, 'Limit'), limit),
      h('button', { class: 'primary', type: 'submit' }, 'Search')
    );
    content.replaceChildren(sectionHead('Release search'), form, results);
    if (state.search.query) run();
  }

  function loadServices(content) {
    const list = h('div');
    const message = h('div');
    const name = h('input', { placeholder: 'Radarr', required: true });
    const kind = h('select', {}, [
      ['radarr', 'Radarr'], ['sonarr', 'Sonarr'], ['lidarr', 'Lidarr'], ['readarr', 'Readarr'], ['prowlarr', 'Prowlarr'],
    ].map(([value, label]) => h('option', { value }, label)));
    const baseUrl = h('input', { placeholder: 'http://127.0.0.1:7878', required: true });
    const apiKey = h('input', { type: 'password', placeholder: 'Service API key', required: true, autocomplete: 'off' });
    const priority = h('input', { type: 'number', value: '0' });
    const submitButton = h('button', { class: 'primary', type: 'submit' }, 'Add service');
    const cancelButton = h('button', {
      class: 'ghost', type: 'button', hidden: true,
      onclick: () => resetForm(),
    }, 'Cancel');
    let editingId = null;

    const payload = () => {
      const data = {
        name: name.value.trim(), kind: kind.value, baseUrl: baseUrl.value.trim(),
        priority: Number(priority.value || 0),
      };
      const key = apiKey.value.trim();
      if (key) data.apiKey = key;
      return data;
    };

    const resetForm = () => {
      editingId = null;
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
      editingId = service.id;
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
      try {
        const services = await request('/api/v1/service');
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
                  try {
                    await request('/api/v1/service/' + service.id, 'PUT', { enable: !service.enable });
                    await refresh();
                  } catch (error) { message.replaceChildren(renderError(error.message)); }
                },
              }, service.enable ? 'Disable' : 'Enable'),
              h('button', {
                class: 'danger small', type: 'button',
                onclick: async () => {
                  if (!confirm('Delete ' + service.name + '?')) return;
                  try {
                    await request('/api/v1/service/' + service.id, 'DELETE');
                    if (editingId === service.id) resetForm();
                    await refresh();
                  } catch (error) { message.replaceChildren(renderError(error.message)); }
                },
              }, 'Delete')
            )
          )
        )));
      } catch (error) {
        list.replaceChildren(renderError(error.message));
      }
    };

    const form = h('form', {
      onsubmit: async (event) => {
        event.preventDefault();
        message.replaceChildren();
        try {
          if (editingId !== null) {
            await request('/api/v1/service/' + editingId, 'PUT', payload());
          } else {
            await request('/api/v1/service', 'POST', payload());
          }
          resetForm();
          await refresh();
        } catch (error) { message.replaceChildren(renderError(error.message)); }
      },
    },
      h('div', { class: 'grid' },
        h('div', { class: 'field' }, h('label', {}, 'Name'), name),
        h('div', { class: 'field' }, h('label', {}, 'Kind'), kind),
        h('div', { class: 'field' }, h('label', {}, 'Base URL'), baseUrl),
        h('div', { class: 'field' }, h('label', {}, 'API key'), apiKey),
        h('div', { class: 'field' }, h('label', {}, 'Priority'), priority)
      ),
      h('div', { class: 'row' },
        submitButton,
        cancelButton,
        h('button', {
          class: 'ghost', type: 'button',
          onclick: async () => {
            message.replaceChildren();
            const data = payload();
            if (!data.apiKey) {
              message.replaceChildren(renderError('Enter the API key to test the connection.'));
              return;
            }
            try {
              const result = await request('/api/v1/service/test', 'POST', data);
              message.replaceChildren(h('div', { class: 'success' },
                'Connection successful' + (result.appName ? ': ' + result.appName : '') + (result.version ? ' ' + result.version : '')));
            } catch (error) { message.replaceChildren(renderError(error.message)); }
          },
        }, 'Test connection')
      ),
      message
    );

    content.replaceChildren(sectionHead('Managed services'), form, h('div', { style: 'height:16px' }), list);
    refresh();
  }

  boot();
})();
