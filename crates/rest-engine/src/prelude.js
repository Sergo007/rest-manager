// What a Postman script finds around itself: `pm`, `console`, the legacy `postman` and `tests`,
// timers. Evaluated once before the scripts of a run. The host gives `__state` (JSON: the
// variables, the request, the response) and the functions `__log`, `__send`, `__dynamic`,
// `__btoa`, `__atob`, `__cookies`; `__collect()` hands back what the scripts changed.
(function (global) {
  const state = JSON.parse(__state);
  const out = { tests: [], error: null, skip: false };
  const own = (object, key) => Object.prototype.hasOwnProperty.call(object, key);

  // console

  function show(value) {
    if (typeof value === 'string') return value;
    if (value instanceof Error) return value.stack && value.stack.indexOf(value.message) >= 0 ? value.stack : String(value);
    if (typeof value === 'function') return '[Function' + (value.name ? ': ' + value.name : '') + ']';
    if (value === undefined) return 'undefined';
    if (value && typeof value === 'object' && typeof value.__show === 'function') return value.__show();
    try {
      const seen = [];
      const text = JSON.stringify(value, function (key, inner) {
        if (inner && typeof inner === 'object') {
          if (seen.indexOf(inner) >= 0) return '[Circular]';
          seen.push(inner);
        }
        if (typeof inner === 'bigint') return String(inner) + 'n';
        return inner;
      }, 2);
      return text === undefined ? String(value) : text;
    } catch (e) {
      return String(value);
    }
  }
  const say = (level) => function () { __log(level, Array.prototype.map.call(arguments, show).join(' ')); };
  global.console = {
    log: say('log'), info: say('info'), debug: say('log'), trace: say('log'), warn: say('warn'), error: say('error'),
    table: say('log'), dir: say('log'), group: say('log'), groupEnd: function () {}, clear: function () {},
    assert: function (condition) { if (!condition) say('error').apply(null, ['Assertion failed:'].concat(Array.prototype.slice.call(arguments, 1))); },
  };

  // variables

  const stored = (value) => value === undefined || value === null ? '' : typeof value === 'string' ? value : typeof value === 'object' ? JSON.stringify(value) : String(value);
  const vars = state.vars;
  const order = ['local', 'environment', 'collection', 'globals'];

  function lookup(name) {
    for (let i = 0; i < order.length; i++) if (own(vars[order[i]], name)) return { value: vars[order[i]][name] };
    return null;
  }

  function replaceIn(text) {
    if (typeof text !== 'string') return text;
    for (let depth = 0; depth < 8 && text.indexOf('{{') >= 0; depth++) {
      let changed = false;
      text = text.replace(/\{\{([^{}\n]+?)\}\}/g, function (whole, name) {
        name = name.trim();
        const found = lookup(name);
        let value = found ? stored(found.value) : name.charAt(0) === '$' ? __dynamic(name) : '';
        if (!found && value === '') return whole;
        changed = true;
        return value;
      });
      if (!changed) break;
    }
    return text;
  }

  function scope(name) {
    const store = vars[name];
    return {
      get: (key) => store[key],
      set: (key, value) => { store[String(key)] = value; },
      unset: (key) => { delete store[key]; },
      has: (key) => own(store, key),
      clear: () => { Object.keys(store).forEach((key) => delete store[key]); },
      toObject: () => Object.assign({}, store),
      toJSON: () => Object.assign({}, store),
      replaceIn: replaceIn,
      name: name,
    };
  }

  // headers

  function header(given, value) {
    if (typeof given === 'string' && value === undefined) {
      const at = given.indexOf(':');
      return at < 0 ? { key: given.trim(), value: '' } : { key: given.slice(0, at).trim(), value: given.slice(at + 1).trim() };
    }
    if (typeof given === 'string') return { key: given, value: stored(value) };
    return { key: String(given && given.key !== undefined ? given.key : ''), value: stored(given && given.value) };
  }

  function HeaderList(list) {
    const find = (key) => list.find((entry) => entry.key.toLowerCase() === String(key).toLowerCase());
    return {
      get: (key) => { const found = find(key); return found ? found.value : undefined; },
      one: (key) => find(key),
      has: (key, value) => { const found = find(key); return !!found && (value === undefined || found.value === value); },
      add: (given, value) => { list.push(header(given, value)); },
      append: (given, value) => { list.push(header(given, value)); },
      upsert: (given, value) => {
        const entry = header(given, value);
        const found = find(entry.key);
        if (found) found.value = entry.value; else list.push(entry);
      },
      remove: (key) => {
        const name = String(typeof key === 'object' && key ? key.key : key).toLowerCase();
        for (let i = list.length - 1; i >= 0; i--) if (list[i].key.toLowerCase() === name) list.splice(i, 1);
      },
      clear: () => { list.length = 0; },
      each: (fn) => list.forEach(fn),
      forEach: (fn) => list.forEach(fn),
      map: (fn) => list.map(fn),
      filter: (fn) => list.filter(fn),
      find: (fn) => list.find(fn),
      all: () => list.slice(),
      count: () => list.length,
      toObject: () => list.reduce((object, entry) => { object[entry.key] = entry.value; return object; }, {}),
      toJSON: () => list.slice(),
      toString: () => list.map((entry) => entry.key + ': ' + entry.value).join('\n'),
      __show: () => show(list),
    };
  }

  // pm.request

  const wire = state.request;

  function cut(raw) {
    let hash = null, query = null;
    let at = raw.indexOf('#');
    if (at >= 0) { hash = raw.slice(at + 1); raw = raw.slice(0, at); }
    at = raw.indexOf('?');
    if (at >= 0) { query = raw.slice(at + 1); raw = raw.slice(0, at); }
    return { base: raw, query: query, hash: hash };
  }
  const queryRows = (query) => (query || '').split('&').filter(Boolean).map((part) => {
    const at = part.indexOf('=');
    return at < 0 ? { key: part, value: '' } : { key: part.slice(0, at), value: part.slice(at + 1) };
  });
  function join(parts, rows) {
    let text = parts.base;
    rows.forEach((row, index) => { text += (index ? '&' : '?') + row.key + (row.value === '' ? '' : '=' + row.value); });
    return parts.hash === null ? text : text + '#' + parts.hash;
  }
  function editQuery(change) {
    const parts = cut(wire.url);
    const rows = queryRows(parts.query);
    change(rows);
    wire.url = join(parts, rows);
  }
  const url = {
    toString: () => wire.url,
    getRaw: () => wire.url,
    toJSON: () => wire.url,
    __show: () => wire.url,
    getHost: () => { const base = cut(wire.url).base.replace(/^[a-z][a-z0-9+.-]*:\/\//i, ''); return base.split('/')[0].replace(/:\d+$/, ''); },
    getPath: () => { const base = cut(wire.url).base.replace(/^[a-z][a-z0-9+.-]*:\/\//i, ''); const at = base.indexOf('/'); return at < 0 ? '/' : base.slice(at); },
    getQueryString: () => cut(wire.url).query || '',
    getPathWithQuery: () => { const query = cut(wire.url).query; return url.getPath() + (query ? '?' + query : ''); },
    addQueryParams: (given) => {
      const list = typeof given === 'string' ? queryRows(given) : (Array.isArray(given) ? given : [given]).map((row) => typeof row === 'string' ? queryRows(row)[0] : { key: String(row.key), value: stored(row.value) });
      editQuery((rows) => { list.forEach((row) => row && rows.push(row)); });
    },
    removeQueryParams: (given) => {
      const names = (Array.isArray(given) ? given : [given]).map((row) => typeof row === 'string' ? row : row.key);
      editQuery((rows) => { for (let i = rows.length - 1; i >= 0; i--) if (names.indexOf(rows[i].key) >= 0) rows.splice(i, 1); });
    },
    query: {
      all: () => queryRows(cut(wire.url).query),
      get: (key) => { const found = queryRows(cut(wire.url).query).find((row) => row.key === key); return found ? found.value : undefined; },
      has: (key) => queryRows(cut(wire.url).query).some((row) => row.key === key),
      add: (given) => url.addQueryParams(given),
      upsert: (given) => editQuery((rows) => {
        const found = rows.find((row) => row.key === given.key);
        if (found) found.value = stored(given.value); else rows.push({ key: String(given.key), value: stored(given.value) });
      }),
      remove: (key) => url.removeQueryParams(key),
      each: (fn) => queryRows(cut(wire.url).query).forEach(fn),
      toObject: () => queryRows(cut(wire.url).query).reduce((object, row) => { object[row.key] = row.value; return object; }, {}),
    },
    variables: {
      all: () => wire.pathVariables.slice(),
      get: (key) => { const found = wire.pathVariables.find((row) => row.key === key); return found ? found.value : undefined; },
      upsert: (given) => {
        const found = wire.pathVariables.find((row) => row.key === given.key);
        if (found) found.value = stored(given.value); else wire.pathVariables.push({ key: String(given.key), value: stored(given.value) });
      },
    },
  };
  const fieldList = (mode) => ({
    all: () => wire.body.mode === mode ? wire.body.fields.slice() : [],
    get: (key) => { const found = wire.body.mode === mode && wire.body.fields.find((row) => row.key === key); return found ? found.value : undefined; },
    add: (given) => { if (wire.body.mode === mode) wire.body.fields.push({ key: String(given.key), value: stored(given.value) }); },
    upsert: (given) => {
      if (wire.body.mode !== mode) return;
      const found = wire.body.fields.find((row) => row.key === given.key);
      if (found) found.value = stored(given.value); else wire.body.fields.push({ key: String(given.key), value: stored(given.value) });
    },
    remove: (key) => { if (wire.body.mode === mode) wire.body.fields = wire.body.fields.filter((row) => row.key !== key); },
    each: (fn) => { if (wire.body.mode === mode) wire.body.fields.forEach(fn); },
    toObject: () => wire.body.mode === mode ? wire.body.fields.reduce((object, row) => { object[row.key] = row.value; return object; }, {}) : {},
  });
  const body = {
    get mode() { return wire.body.mode === 'none' ? undefined : wire.body.mode; },
    set mode(value) { wire.body.mode = value || 'none'; },
    get raw() { return wire.body.raw; },
    set raw(value) { wire.body.raw = stored(value); if (wire.body.mode === 'none') wire.body.mode = 'raw'; },
    urlencoded: fieldList('urlencoded'),
    formdata: fieldList('formdata'),
    get graphql() { return { query: wire.body.raw, variables: wire.body.variables }; },
    update: (given) => {
      if (typeof given === 'string') { wire.body.mode = 'raw'; wire.body.raw = given; return; }
      const next = bodyOf(given);
      wire.body.mode = next.mode; wire.body.raw = next.raw; wire.body.fields = next.fields; wire.body.variables = next.variables;
      if (next.language) wire.body.language = next.language;
    },
    toString: () => wire.body.mode === 'urlencoded' ? wire.body.fields.map((row) => encodeURIComponent(row.key) + '=' + encodeURIComponent(row.value)).join('&') : wire.body.raw,
    toJSON: () => ({ mode: wire.body.mode, raw: wire.body.raw }),
  };
  const request = {
    get method() { return wire.method; },
    set method(value) { wire.method = String(value).toUpperCase(); },
    get url() { return url; },
    set url(value) { wire.url = String(value && value.raw !== undefined ? value.raw : value); },
    headers: HeaderList(wire.headers),
    body: body,
    get name() { return state.name; },
    addHeader: (given) => request.headers.add(given),
    upsertHeader: (given) => request.headers.upsert(given),
    removeHeader: (key) => request.headers.remove(key),
    getHeaders: () => request.headers.toObject(),
    addQueryParams: (given) => url.addQueryParams(given),
    removeQueryParams: (given) => url.removeQueryParams(given),
    toJSON: () => ({ method: wire.method, url: wire.url, header: wire.headers.slice(), body: body.toJSON() }),
    __show: () => show(request.toJSON()),
  };

  // responses

  function Response(given) {
    let parsed, parsedAt = false;
    const response = {
      __response: true,
      code: given.code,
      status: given.status,
      responseTime: given.time,
      responseSize: given.size,
      headers: HeaderList(given.headers),
      reason: () => given.status,
      text: () => given.body,
      json: () => {
        if (!parsedAt) {
          let text = given.body;
          if (text.charCodeAt(0) === 0xfeff) text = text.slice(1);
          parsed = JSON.parse(text);
          parsedAt = true;
        }
        return parsed;
      },
      size: () => ({ body: given.size, header: 0, total: given.size }),
      toJSON: () => ({ code: given.code, status: given.status, header: given.headers, body: given.body, responseTime: given.time }),
      __show: () => show({ code: given.code, status: given.status, headers: given.headers, body: given.body }),
    };
    Object.defineProperty(response, 'to', { get: () => new Assertion(response) });
    return response;
  }

  // assertions: the part of chai's `expect` that tests use

  function AssertionError(message) {
    const error = new Error(message);
    error.name = 'AssertionError';
    return error;
  }

  function type(value) {
    if (value === null) return 'null';
    if (Array.isArray(value)) return 'array';
    if (value instanceof RegExp) return 'regexp';
    if (value instanceof Date) return 'date';
    if (value instanceof Error) return 'error';
    if (value && typeof value.then === 'function') return 'promise';
    return typeof value;
  }

  function same(a, b) {
    if (a === b) return true;
    if (typeof a === 'number' && typeof b === 'number') return a !== a && b !== b;
    if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
    if (a instanceof Date && b instanceof Date) return a.getTime() === b.getTime();
    if (a instanceof RegExp && b instanceof RegExp) return String(a) === String(b);
    if (Array.isArray(a) !== Array.isArray(b)) return false;
    const keys = Object.keys(a);
    if (keys.length !== Object.keys(b).length) return false;
    return keys.every((key) => own(b, key) && same(a[key], b[key]));
  }

  const brief = (value) => { const text = show(value); return typeof value === 'string' ? "'" + (text.length > 200 ? text.slice(0, 200) + '…' : text) + "'" : text.length > 200 ? text.slice(0, 200) + '…' : text; };

  function Assertion(object, message) {
    this._object = object;
    this._message = message;
    this._not = false;
    this._deep = false;
    this._any = false;
    this._own = false;
    this._nested = false;
  }
  const proto = Assertion.prototype;
  ['to', 'be', 'been', 'is', 'that', 'which', 'and', 'has', 'have', 'with', 'at', 'of', 'same', 'but', 'does', 'still', 'also', 'itself'].forEach((word) => {
    Object.defineProperty(proto, word, { get: function () { return this; } });
  });
  const flag = (name, key) => Object.defineProperty(proto, name, { get: function () { this[key] = true; return this; } });
  flag('not', '_not'); flag('deep', '_deep'); flag('any', '_any'); flag('own', '_own'); flag('nested', '_nested');
  Object.defineProperty(proto, 'all', { get: function () { this._any = false; return this; } });

  proto._check = function (passed, what, whatNot) {
    if (this._not ? passed : !passed) {
      throw AssertionError((this._message ? this._message + ': ' : '') + 'expected ' + (this._not ? whatNot || 'not ' + what : what));
    }
    return this;
  };
  const check = (name, test, what) => Object.defineProperty(proto, name, {
    get: function () { const object = this._object; return this._check(test(object), brief(object) + ' to ' + what, brief(object) + ' not to ' + what); },
  });
  const isResponse = (object) => !!object && object.__response === true;
  Object.defineProperty(proto, 'ok', {
    get: function () {
      const object = this._object;
      if (isResponse(object)) return this._check(object.code >= 200 && object.code < 300, 'response to have a 2xx status code but got ' + object.code, 'response not to have a 2xx status code but got ' + object.code);
      return this._check(!!object, brief(object) + ' to be truthy', brief(object) + ' to be falsy');
    },
  });
  check('true', (object) => object === true, 'be true');
  check('false', (object) => object === false, 'be false');
  check('null', (object) => object === null, 'be null');
  check('undefined', (object) => object === undefined, 'be undefined');
  check('NaN', (object) => object !== object, 'be NaN');
  check('exist', (object) => object !== null && object !== undefined, 'exist');
  check('exists', (object) => object !== null && object !== undefined, 'exist');
  check('empty', (object) => object === null || object === undefined ? false : typeof object === 'string' || Array.isArray(object) ? object.length === 0 : typeof object === 'object' ? Object.keys(object).length === 0 : false, 'be empty');
  check('finite', (object) => typeof object === 'number' && isFinite(object), 'be a finite number');
  const statusClass = (name, test) => Object.defineProperty(proto, name, {
    get: function () { const object = this._object; return this._check(isResponse(object) && test(object.code), 'response to be ' + name + ' but got ' + (object && object.code)); },
  });
  statusClass('success', (code) => code >= 200 && code < 300);
  statusClass('info', (code) => code >= 100 && code < 200);
  statusClass('redirection', (code) => code >= 300 && code < 400);
  statusClass('clientError', (code) => code >= 400 && code < 500);
  statusClass('serverError', (code) => code >= 500 && code < 600);
  statusClass('error', (code) => code >= 400 && code < 600);
  statusClass('accepted', (code) => code === 202);
  statusClass('badRequest', (code) => code === 400);
  statusClass('unauthorized', (code) => code === 401);
  statusClass('forbidden', (code) => code === 403);
  statusClass('notFound', (code) => code === 404);
  statusClass('rateLimited', (code) => code === 429);
  Object.defineProperty(proto, 'json', {
    get: function () {
      const object = this._object;
      let passed = false;
      try { passed = isResponse(object) ? (object.json(), true) : (JSON.parse(object), true); } catch (e) { passed = false; }
      return this._check(passed, 'the body to be JSON');
    },
  });

  proto.equal = proto.equals = proto.eq = function (expected, message) {
    if (message) this._message = message;
    const object = this._object;
    return this._check(this._deep ? same(object, expected) : object === expected, brief(object) + ' to ' + (this._deep ? 'deeply ' : '') + 'equal ' + brief(expected));
  };
  proto.eql = proto.eqls = function (expected, message) {
    if (message) this._message = message;
    return this._check(same(this._object, expected), brief(this._object) + ' to deeply equal ' + brief(expected));
  };
  proto.a = proto.an = function (expected, message) {
    if (message) this._message = message;
    const actual = type(this._object);
    return this._check(actual === String(expected).toLowerCase(), brief(this._object) + ' to be ' + (/^[aeiou]/i.test(expected) ? 'an ' : 'a ') + expected);
  };
  proto.instanceof = proto.instanceOf = function (constructor) {
    return this._check(this._object instanceof constructor, brief(this._object) + ' to be an instance of ' + (constructor && constructor.name));
  };
  proto.include = proto.includes = proto.contain = proto.contains = function (expected, message) {
    if (message) this._message = message;
    const object = this._object;
    let passed;
    if (typeof object === 'string') passed = object.indexOf(expected) >= 0;
    else if (Array.isArray(object)) passed = object.some((entry) => this._deep ? same(entry, expected) : entry === expected);
    else if (object && typeof object === 'object' && expected && typeof expected === 'object') passed = Object.keys(expected).every((key) => this._deep ? same(object[key], expected[key]) : object[key] === expected[key]);
    else if (object && typeof object === 'object') passed = own(object, expected);
    else passed = false;
    return this._check(passed, brief(object) + ' to include ' + brief(expected));
  };
  const compare = (names, test, word) => names.forEach((name) => {
    proto[name] = function (expected, message) {
      if (message) this._message = message;
      const object = this._lengthOf ? this._object.length : this._object;
      return this._check(test(object, expected), brief(object) + ' to be ' + word + ' ' + brief(expected));
    };
  });
  compare(['above', 'gt', 'greaterThan'], (a, b) => a > b, 'above');
  compare(['below', 'lt', 'lessThan'], (a, b) => a < b, 'below');
  compare(['least', 'gte', 'greaterThanOrEqual'], (a, b) => a >= b, 'at least');
  compare(['most', 'lte', 'lessThanOrEqual'], (a, b) => a <= b, 'at most');
  proto.within = function (low, high) {
    const object = this._object;
    return this._check(object >= low && object <= high, brief(object) + ' to be within ' + low + '..' + high);
  };
  proto.closeTo = proto.approximately = function (expected, delta) {
    return this._check(Math.abs(this._object - expected) <= delta, brief(this._object) + ' to be close to ' + expected + ' +/- ' + delta);
  };
  function dig(object, path) {
    const parts = String(path).replace(/\[(\d+)\]/g, '.$1').split('.').filter((part) => part !== '');
    let at = object;
    for (let i = 0; i < parts.length; i++) {
      if (at === null || at === undefined || !(parts[i] in Object(at))) return { found: false };
      at = at[parts[i]];
    }
    return { found: true, value: at };
  }
  proto.property = function (name, value, message) {
    if (message) this._message = message;
    const object = this._object;
    const got = this._nested ? dig(object, name) : object !== null && object !== undefined && (this._own ? own(object, name) : name in Object(object)) ? { found: true, value: object[name] } : { found: false };
    if (arguments.length > 1) {
      this._check(got.found && (this._deep ? same(got.value, value) : got.value === value), brief(object) + ' to have property ' + brief(name) + ' of ' + brief(value) + (got.found ? ', but got ' + brief(got.value) : ''));
    } else {
      this._check(got.found, brief(object) + ' to have property ' + brief(name));
    }
    const next = new Assertion(got.value, this._message);
    return next;
  };
  proto.ownProperty = proto.haveOwnProperty = function (name) { this._own = true; return this.property.apply(this, arguments); };
  proto.lengthOf = proto.length = function (expected, message) {
    if (message) this._message = message;
    const object = this._object;
    const length = object === null || object === undefined ? undefined : object.length !== undefined ? object.length : object.size;
    if (expected === undefined) { this._lengthOf = true; return this; }
    return this._check(length === expected, brief(object) + ' to have a length of ' + expected + ' but got ' + length);
  };
  proto.match = proto.matches = function (pattern, message) {
    if (message) this._message = message;
    return this._check(pattern.test(this._object), brief(this._object) + ' to match ' + pattern);
  };
  proto.string = function (expected) {
    return this._check(typeof this._object === 'string' && this._object.indexOf(expected) >= 0, brief(this._object) + ' to contain ' + brief(expected));
  };
  proto.keys = proto.key = function () {
    const expected = Array.isArray(arguments[0]) ? arguments[0] : arguments[0] && typeof arguments[0] === 'object' ? Object.keys(arguments[0]) : Array.prototype.slice.call(arguments);
    const actual = Object.keys(Object(this._object));
    const passed = this._any ? expected.some((key) => actual.indexOf(key) >= 0) : expected.every((key) => actual.indexOf(key) >= 0);
    return this._check(passed, brief(this._object) + ' to have ' + (this._any ? 'any of the keys ' : 'keys ') + brief(expected));
  };
  proto.oneOf = function (list, message) {
    if (message) this._message = message;
    return this._check(list.some((entry) => this._deep ? same(entry, this._object) : entry === this._object), brief(this._object) + ' to be one of ' + brief(list));
  };
  proto.members = function (list) {
    const object = this._object;
    const has = (whole, part) => part.every((entry) => whole.some((other) => this._deep ? same(entry, other) : entry === other));
    return this._check(Array.isArray(object) && has(object, list) && has(list, object), brief(object) + ' to have the same members as ' + brief(list));
  };
  proto.satisfy = proto.satisfies = function (test, message) {
    if (message) this._message = message;
    return this._check(!!test(this._object), brief(this._object) + ' to satisfy the given test');
  };
  proto.throw = proto.throws = proto.Throw = function (expected) {
    let thrown = null, did = false;
    try { this._object(); } catch (e) { thrown = e; did = true; }
    let passed = did;
    if (did && typeof expected === 'string') passed = String(thrown && thrown.message).indexOf(expected) >= 0;
    else if (did && expected instanceof RegExp) passed = expected.test(String(thrown && thrown.message));
    else if (did && typeof expected === 'function') passed = thrown instanceof expected;
    return this._check(passed, 'the function to throw' + (did ? ', but it threw ' + brief(thrown) : ''), 'the function not to throw, but it threw ' + brief(thrown));
  };
  // the response's own
  proto.status = function (expected) {
    const object = this._object;
    if (typeof expected === 'number') return this._check(object.code === expected, 'response to have status code ' + expected + ' but got ' + object.code, 'response not to have status code ' + expected);
    return this._check(object.status === expected, 'response to have status reason ' + brief(expected) + ' but got ' + brief(object.status));
  };
  proto.header = function (name, value) {
    const object = this._object;
    const got = object.headers.get(name);
    if (value === undefined) return this._check(got !== undefined, 'response to have header ' + name);
    return this._check(got === value, 'response to have header ' + name + ' of ' + brief(value) + ' but got ' + brief(got));
  };
  proto.body = function (expected) {
    const text = this._object.text();
    if (expected === undefined) return this._check(text.length > 0, 'response to have a body');
    if (expected instanceof RegExp) return this._check(expected.test(text), 'response body to match ' + expected);
    return this._check(text === expected, 'response body to be ' + brief(expected));
  };
  proto.jsonBody = function (path, value) {
    let json, parsed = true;
    try { json = this._object.json(); } catch (e) { parsed = false; }
    if (path === undefined) return this._check(parsed, 'response to have a JSON body');
    if (typeof path === 'object') return this._check(parsed && same(json, path), 'response to have the JSON body ' + brief(path));
    const got = parsed ? dig(json, path) : { found: false };
    if (arguments.length > 1) return this._check(got.found && same(got.value, value), 'response body to have ' + path + ' of ' + brief(value));
    return this._check(got.found, 'response body to have ' + path);
  };
  const expect = (value, message) => new Assertion(value, message);
  expect.fail = (message) => { throw AssertionError(message || 'expect.fail()'); };

  // pm

  const response = state.response ? Response(state.response) : undefined;
  let origin = '';

  function fail(error, where) {
    const text = (where ? where + ': ' : '') + (error && error.name && error.message !== undefined ? error.name + ': ' + error.message : show(error));
    __log('error', text);
    if (!out.error) out.error = text;
  }

  function test(name, body) {
    const result = { name: String(name), passed: true, skipped: false, error: '' };
    out.tests.push(result);
    const failed = (error) => { result.passed = false; result.error = error && error.message !== undefined ? (error.name && error.name !== 'Error' ? error.name + ': ' : '') + error.message : show(error); };
    try {
      const returned = body();
      if (returned && typeof returned.then === 'function') returned.then(undefined, failed);
    } catch (error) {
      failed(error);
    }
    return pm;
  }
  test.skip = (name) => { out.tests.push({ name: String(name), passed: true, skipped: true, error: '' }); return pm; };
  test.index = () => out.tests.length;

  function bodyOf(given) {
    const next = { mode: 'none', raw: '', language: '', variables: '', fields: [] };
    if (given === undefined || given === null) return next;
    if (typeof given === 'string') { next.mode = 'raw'; next.raw = given; return next; }
    const rows = (list) => typeof list === 'string' ? queryRows(list).map((row) => ({ key: decodeURIComponent(row.key), value: decodeURIComponent(row.value) })) : Array.isArray(list) ? list.filter((row) => row && !row.disabled).map((row) => ({ key: String(row.key), value: stored(row.value), kind: row.type === 'file' ? 'file' : '', src: row.src ? String(row.src) : '' })) : list && typeof list === 'object' ? Object.keys(list).map((key) => ({ key: key, value: stored(list[key]) })) : [];
    const mode = given.mode || (given.raw !== undefined ? 'raw' : given.urlencoded ? 'urlencoded' : given.formdata ? 'formdata' : 'none');
    next.mode = mode;
    if (mode === 'raw') {
      next.raw = stored(given.raw);
      next.language = (given.options && given.options.raw && given.options.raw.language) || (typeof given.raw === 'object' && given.raw !== null ? 'json' : '');
    } else if (mode === 'urlencoded') next.fields = rows(given.urlencoded);
    else if (mode === 'formdata') next.fields = rows(given.formdata);
    else if (mode === 'graphql') { next.raw = stored(given.graphql && given.graphql.query); next.variables = stored(given.graphql && given.graphql.variables); }
    else if (mode === 'file') next.raw = stored(given.file && given.file.src);
    else next.mode = 'none';
    return next;
  }

  function wireOf(given) {
    if (typeof given === 'string') given = { url: given };
    if (!given || typeof given !== 'object') throw new TypeError('pm.sendRequest: a URL or a request is expected');
    const address = given.url && typeof given.url === 'object' ? (given.url.raw !== undefined ? given.url.raw : String(given.url)) : given.url;
    const list = [];
    const from = given.header !== undefined ? given.header : given.headers;
    if (typeof from === 'string') from.split('\n').filter((line) => line.trim()).forEach((line) => list.push(header(line)));
    else if (Array.isArray(from)) from.forEach((entry) => { if (entry && !entry.disabled) list.push(header(entry)); });
    else if (from && typeof from.all === 'function') from.all().forEach((entry) => list.push(header(entry)));
    else if (from && typeof from === 'object') Object.keys(from).forEach((key) => list.push({ key: key, value: stored(from[key]) }));
    const sent = bodyOf(given.body !== undefined ? given.body : given.data);
    sent.raw = replaceIn(sent.raw);
    sent.fields.forEach((row) => { row.value = replaceIn(row.value); });
    list.forEach((entry) => { entry.key = replaceIn(entry.key); entry.value = replaceIn(entry.value); });
    return { method: String(given.method || 'GET').toUpperCase(), url: replaceIn(String(address || '')), headers: list, body: sent, pathVariables: [] };
  }

  function sendRequest(given, callback) {
    let error = null, answer;
    try {
      const got = JSON.parse(__send(JSON.stringify(wireOf(given))));
      if (got.error) { error = new Error(got.error); error.code = got.code || 'ECONNREFUSED'; }
      else answer = Response(got);
    } catch (e) {
      error = e;
    }
    // The callback runs after the rest of the script, as it does where the request is truly asynchronous.
    const settled = Promise.resolve().then(() => {
      if (typeof callback === 'function') {
        try { callback(error, answer); } catch (e) { fail(e, origin_of(settled)); }
        return answer;
      }
      if (error) throw error;
      return answer;
    });
    settled.__origin = origin;
    // A promise nobody waits for must not lose its error silently when there is a callback.
    if (typeof callback === 'function') settled.catch(function () {});
    return settled;
  }
  const origin_of = (promise) => promise.__origin || origin;

  // cookies: the jar every request shares, asked by address

  const cookieAsk = (ask) => {
    const got = JSON.parse(__cookies(JSON.stringify(ask)));
    if (got.error) throw new Error(got.error);
    return got;
  };
  const cookieOf = (kept) => {
    const cookie = { name: kept.name, value: kept.value, domain: kept.domain, path: kept.path, secure: !!kept.secure, httpOnly: !!kept.httpOnly, hostOnly: !!kept.hostOnly };
    if (typeof kept.expires === 'number') cookie.expires = new Date(kept.expires * 1000);
    if (kept.sameSite) cookie.sameSite = kept.sameSite;
    return cookie;
  };
  const addressOf = (url) => replaceIn(url && typeof url === 'object' ? (url.raw !== undefined ? String(url.raw) : String(url)) : String(url === undefined || url === null ? '' : url));
  const cookiesAt = (url) => cookieAsk({ op: 'list', url: addressOf(url) }).cookies.map(cookieOf);
  // A cookie as Set-Cookie writes it.
  function cookieText(given) {
    const name = String(given.name !== undefined ? given.name : given.key !== undefined ? given.key : '');
    if (!name) throw new TypeError('pm.cookies: a cookie needs a name');
    let text = name + '=' + stored(given.value);
    if (given.domain) text += '; Domain=' + given.domain;
    if (given.path) text += '; Path=' + given.path;
    if (given.expires !== undefined && given.expires !== null) {
      const at = given.expires instanceof Date ? given.expires : new Date(given.expires);
      if (!isNaN(at.getTime())) text += '; Expires=' + at.toUTCString();
    }
    if (typeof given.maxAge === 'number') text += '; Max-Age=' + Math.floor(given.maxAge);
    if (given.secure) text += '; Secure';
    if (given.httpOnly) text += '; HttpOnly';
    if (given.sameSite) text += '; SameSite=' + given.sameSite;
    return text;
  }
  // The callback runs after the rest of the script, as sendRequest's does; without one the answer is a promise's.
  function later(callback, work) {
    let error = null, value;
    try { value = work(); } catch (e) { error = e; }
    const settled = Promise.resolve().then(() => {
      if (typeof callback === 'function') {
        try { callback(error, value); } catch (e) { fail(e, origin_of(settled)); }
        return value;
      }
      if (error) throw error;
      return value;
    });
    settled.__origin = origin;
    if (typeof callback === 'function') settled.catch(function () {});
    return settled;
  }
  const cookieJar = {
    get: (url, name, callback) => later(callback, () => {
      const found = cookiesAt(url).find((cookie) => cookie.name === String(name));
      return found ? found.value : undefined;
    }),
    getAll: (url, options, callback) => later(typeof options === 'function' ? options : callback, () => cookiesAt(url)),
    set: (url, name, value, callback) => {
      const whole = name !== null && typeof name === 'object';
      const done = whole || typeof value === 'function' ? value : callback;
      return later(done, () => cookieOf(cookieAsk({ op: 'set', url: addressOf(url), text: cookieText(whole ? name : { name: name, value: typeof value === 'function' ? '' : value }) }).cookie));
    },
    unset: (url, name, callback) => later(callback, () => { cookieAsk({ op: 'unset', url: addressOf(url), name: String(name) }); }),
    clear: (url, callback) => later(callback, () => { cookieAsk({ op: 'clear', url: addressOf(url) }); }),
  };
  // pm.cookies: those the request's address carries, read from the jar when asked.
  const here = () => { try { return cookiesAt(wire.url); } catch (e) { return []; } };
  const cookies = {
    get: (name) => { const found = here().find((cookie) => cookie.name === String(name)); return found ? found.value : undefined; },
    one: (name) => here().find((cookie) => cookie.name === String(name)),
    has: (name, value) => here().some((cookie) => cookie.name === String(name) && (value === undefined || cookie.value === value)),
    all: () => here(),
    count: () => here().length,
    each: (fn) => here().forEach(fn),
    forEach: (fn) => here().forEach(fn),
    map: (fn) => here().map(fn),
    filter: (fn) => here().filter(fn),
    find: (fn) => here().find(fn),
    toObject: () => here().reduce((object, cookie) => { object[cookie.name] = cookie.value; return object; }, {}),
    toJSON: () => here(),
    toString: () => here().map((cookie) => cookie.name + '=' + cookie.value).join('; '),
    jar: () => cookieJar,
    __show: () => show(here()),
  };

  const iterationData = { get: () => undefined, has: () => false, toObject: () => ({}), toJSON: () => ({}), unset: () => {} };
  const variables = {
    get: (key) => { const found = lookup(key); return found ? found.value : undefined; },
    set: (key, value) => { vars.local[String(key)] = value; },
    unset: (key) => { delete vars.local[key]; },
    has: (key) => !!lookup(key),
    clear: () => { Object.keys(vars.local).forEach((key) => delete vars.local[key]); },
    toObject: () => Object.assign({}, vars.globals, vars.collection, vars.environment, vars.local),
    replaceIn: replaceIn,
  };
  const environment = scope('environment');
  environment.name = state.environmentName || '';
  const pm = {
    info: { eventName: state.event, requestName: state.name, requestId: '', iteration: 0, iterationCount: 1 },
    variables: variables,
    environment: environment,
    collectionVariables: scope('collection'),
    globals: scope('globals'),
    iterationData: iterationData,
    request: request,
    response: response,
    cookies: cookies,
    test: test,
    expect: expect,
    sendRequest: sendRequest,
    execution: {
      skipRequest: () => { out.skip = true; },
      setNextRequest: () => {},
      location: Object.assign([], { current: state.name }),
    },
    setNextRequest: () => {},
    require: (name) => require(name),
    visualizer: { set: () => {}, clear: () => {} },
  };
  global.pm = pm;

  // what older scripts use

  global.postman = {
    setEnvironmentVariable: (key, value) => environment.set(key, value),
    getEnvironmentVariable: (key) => environment.get(key),
    clearEnvironmentVariable: (key) => environment.unset(key),
    clearEnvironmentVariables: () => environment.clear(),
    setGlobalVariable: (key, value) => pm.globals.set(key, value),
    getGlobalVariable: (key) => pm.globals.get(key),
    clearGlobalVariable: (key) => pm.globals.unset(key),
    clearGlobalVariables: () => pm.globals.clear(),
    getResponseHeader: (key) => response ? response.headers.get(key) : undefined,
    getResponseCookie: (name) => cookies.one(name),
    setNextRequest: () => {},
  };
  global.tests = {};
  global.environment = vars.environment;
  global.globals = vars.globals;
  global.data = {};
  global.iteration = 0;
  global.request = { url: wire.url, method: wire.method, headers: request.headers.toObject(), data: wire.body.mode === 'raw' ? wire.body.raw : wire.body.fields.reduce((object, row) => { object[row.key] = row.value; return object; }, {}), name: state.name };
  if (response) {
    global.responseBody = response.text();
    global.responseCode = { code: response.code, name: response.status, detail: response.status };
    global.responseHeaders = response.headers.toObject();
    global.responseTime = response.responseTime;
  }
  global.atob = (text) => __atob(String(text));
  global.btoa = (text) => __btoa(String(text));
  global.xml2Json = () => { throw new Error('xml2Json is not available here.'); };
  const modules = {
    uuid: { v4: () => __dynamic('$guid') },
    atob: global.atob,
    btoa: global.btoa,
  };
  global.require = function require(name) {
    if (own(modules, name)) return modules[name];
    throw new Error("require('" + name + "'): this module is not available in rest-manager's scripts.");
  };

  // timers: kept here, run by the host once the script has returned

  const timers = [];
  let timerId = 0, clock = 0;
  global.setTimeout = function (fn, delay) {
    const args = Array.prototype.slice.call(arguments, 2);
    timers.push({ id: ++timerId, at: clock + Math.max(0, Number(delay) || 0), fn: fn, args: args, origin: origin });
    return timerId;
  };
  global.setImmediate = (fn) => global.setTimeout(fn, 0);
  global.clearTimeout = global.clearImmediate = function (id) {
    const at = timers.findIndex((timer) => timer.id === id);
    if (at >= 0) timers.splice(at, 1);
  };
  global.setInterval = function () { throw new Error('setInterval is not available in scripts; use setTimeout.'); };
  global.clearInterval = global.clearTimeout;

  // the host's side

  global.__begin = (where) => { origin = where; };
  global.__uncaught = (error) => fail(error, origin);
  global.__failed = () => out.error !== null;
  /** How long to wait for the next timer, in ms; -1 when there is none. */
  global.__nextTimer = () => {
    if (!timers.length) return -1;
    timers.sort((a, b) => a.at - b.at || a.id - b.id);
    return Math.max(0, timers[0].at - clock);
  };
  global.__fireTimer = () => {
    const timer = timers.shift();
    if (!timer) return;
    clock = Math.max(clock, timer.at);
    try { timer.fn.apply(undefined, timer.args); } catch (e) { fail(e, timer.origin); }
  };
  global.__collect = () => {
    Object.keys(global.tests).forEach((name) => { out.tests.push({ name: name, passed: !!global.tests[name], skipped: false, error: global.tests[name] ? '' : 'tests[' + JSON.stringify(name) + '] is false' }); });
    global.tests = {};
    const strings = (store) => Object.keys(store).reduce((object, key) => { object[key] = stored(store[key]); return object; }, {});
    return JSON.stringify({
      vars: { globals: strings(vars.globals), collection: strings(vars.collection), environment: strings(vars.environment), local: strings(vars.local) },
      request: wire,
      tests: out.tests,
      error: out.error,
      skip: out.skip,
    });
  };
})(globalThis);
