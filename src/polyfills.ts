// The app runs in the system WebView: Chromium (WebView2) on Windows, but on
// macOS the WebKit of the installed OS, which can be years old. Fill in the
// newer built-ins our dependencies use (foliate-js parses EPUB metadata with
// Object.groupBy / Map.groupBy). pdf.js brings its own, via its legacy build.
// Imported first, before anything else runs.

type Key = PropertyKey;
// Typed loosely on purpose: the point is that these may be missing at runtime.
const O = Object as unknown as Record<string, unknown>;
const M = Map as unknown as Record<string, unknown>;
const P = Promise as unknown as Record<string, unknown>;

if (!O.groupBy) {
  Object.defineProperty(Object, "groupBy", {
    configurable: true,
    writable: true,
    value<T>(items: Iterable<T>, key: (item: T, i: number) => Key) {
      const out: Record<Key, T[]> = Object.create(null);
      let i = 0;
      for (const item of items) (out[key(item, i++)] ??= []).push(item);
      return out;
    },
  });
}

if (!M.groupBy) {
  Object.defineProperty(Map, "groupBy", {
    configurable: true,
    writable: true,
    value<T, K>(items: Iterable<T>, key: (item: T, i: number) => K) {
      const out = new Map<K, T[]>();
      let i = 0;
      for (const item of items) {
        const k = key(item, i++);
        const list = out.get(k);
        if (list) list.push(item);
        else out.set(k, [item]);
      }
      return out;
    },
  });
}

if (!P.withResolvers) {
  Object.defineProperty(Promise, "withResolvers", {
    configurable: true,
    writable: true,
    value<T>() {
      let resolve!: (v: T | PromiseLike<T>) => void;
      let reject!: (e?: unknown) => void;
      const promise = new Promise<T>((res, rej) => {
        resolve = res;
        reject = rej;
      });
      return { promise, resolve, reject };
    },
  });
}

if (!P.try) {
  Object.defineProperty(Promise, "try", {
    configurable: true,
    writable: true,
    value<T>(fn: (...args: unknown[]) => T, ...args: unknown[]) {
      return new Promise<T>((resolve) => resolve(fn(...args)));
    },
  });
}

for (const proto of [Array.prototype] as unknown[] as { findLast?: unknown; findLastIndex?: unknown }[]) {
  if (!proto.findLast) {
    Object.defineProperty(proto, "findLast", {
      configurable: true,
      writable: true,
      value<T>(this: T[], pred: (v: T, i: number, a: T[]) => unknown) {
        for (let i = this.length - 1; i >= 0; i--) if (pred(this[i], i, this)) return this[i];
        return undefined;
      },
    });
  }
  if (!proto.findLastIndex) {
    Object.defineProperty(proto, "findLastIndex", {
      configurable: true,
      writable: true,
      value<T>(this: T[], pred: (v: T, i: number, a: T[]) => unknown) {
        for (let i = this.length - 1; i >= 0; i--) if (pred(this[i], i, this)) return i;
        return -1;
      },
    });
  }
}

export {};
