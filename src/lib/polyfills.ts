// Newer APIs that pdf.js (beyond what its legacy build polyfills) and
// foliate-js use, missing from older system WebViews such as WebKit 17 on
// macOS 14. Without them EPUBs fail to open and PDFs open with every glyph
// missing (pdf.js ignores the error and draws the rest).
// Imported first by main.tsx, and by the pdf.js worker, which has its own globals.

type Proto = Record<string, unknown>;
const define = (target: object, name: string, value: unknown) => {
  if (typeof (target as Proto)[name] !== "function") {
    Object.defineProperty(target, name, { value, writable: true, configurable: true });
  }
};

// Safari 17.4
define(Promise, "withResolvers", function withResolvers<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
});

// Safari 17.4
define(Object, "groupBy", function groupBy<T, K extends PropertyKey>(items: Iterable<T>, key: (item: T, i: number) => K) {
  const out: Partial<Record<K, T[]>> = Object.create(null);
  let i = 0;
  for (const item of items) (out[key(item, i++)] ??= []).push(item);
  return out;
});
define(Map, "groupBy", function groupBy<T, K>(items: Iterable<T>, key: (item: T, i: number) => K) {
  const out = new Map<K, T[]>();
  let i = 0;
  for (const item of items) {
    const k = key(item, i++);
    const list = out.get(k);
    if (list) list.push(item);
    else out.set(k, [item]);
  }
  return out;
});

// Safari 17.4. Copies instead of moving and leaves the original attached,
// which is all pdf.js relies on.
function transferToFixedLength(this: ArrayBuffer, length = this.byteLength) {
  const out = new ArrayBuffer(length);
  new Uint8Array(out).set(new Uint8Array(this, 0, Math.min(length, this.byteLength)));
  return out;
}
define(ArrayBuffer.prototype, "transferToFixedLength", transferToFixedLength);
define(ArrayBuffer.prototype, "transfer", transferToFixedLength);

// Safari 18
async function bytes(this: Body | Blob) {
  return new Uint8Array(await this.arrayBuffer());
}
if (typeof Response !== "undefined") define(Response.prototype, "bytes", bytes);
if (typeof Blob !== "undefined") define(Blob.prototype, "bytes", bytes);

export {};
