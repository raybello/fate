// The byte ring shared by the network worker and the game (FATE-55). Its
// twin, with the layout, is crates/transport/src/ring.rs: change both
// together. Single producer, single consumer, in a SharedArrayBuffer.

export const HEAD = 0;
export const TAIL = 1;
export const CAPACITY = 2;
export const DROPPED = 3;
export const HEADER_BYTES = 16;

export const DATAGRAM = 0;
export const EVENT = 1;
export const STATUS = 2;

/** A ring's SharedArrayBuffer with `cap` data bytes (a power of two). */
export function createRing(cap) {
  const sab = new SharedArrayBuffer(HEADER_BYTES + cap);
  new Int32Array(sab, 0, 4)[CAPACITY] = cap;
  return sab;
}

export class Ring {
  constructor(sab) {
    this.ctrl = new Int32Array(sab, 0, 4);
    this.data = new Uint8Array(sab, HEADER_BYTES);
    this.cap = this.ctrl[CAPACITY] >>> 0;
    this.mask = this.cap - 1;
  }

  copyIn(at, src) {
    const off = at & this.mask;
    const first = Math.min(this.cap - off, src.length);
    this.data.set(src.subarray(0, first), off);
    if (first < src.length) this.data.set(src.subarray(first), 0);
  }

  copyOut(at, n) {
    const out = new Uint8Array(n);
    const off = at & this.mask;
    const first = Math.min(this.cap - off, n);
    out.set(this.data.subarray(off, off + first));
    if (first < n) out.set(this.data.subarray(0, n - first), first);
    return out;
  }

  /** Writes a record; false (and counted) when it does not fit. */
  push(kind, payload) {
    const len = payload.length;
    const need = 4 + Math.ceil(len / 4) * 4;
    const head = Atomics.load(this.ctrl, HEAD) >>> 0;
    const tail = Atomics.load(this.ctrl, TAIL) >>> 0;
    const used = (head - tail) >>> 0;
    if (len >= 1 << 24 || need > this.cap - used) {
      Atomics.add(this.ctrl, DROPPED, 1);
      return false;
    }
    const word = ((kind << 24) | len) >>> 0;
    this.copyIn(head, new Uint8Array([word & 255, (word >>> 8) & 255, (word >>> 16) & 255, word >>> 24]));
    this.copyIn((head + 4) >>> 0, payload);
    Atomics.store(this.ctrl, HEAD, (head + need) | 0);
    Atomics.notify(this.ctrl, HEAD);
    return true;
  }

  /** The next record as `{ kind, bytes }`, or null when empty. */
  pop() {
    const head = Atomics.load(this.ctrl, HEAD) >>> 0;
    const tail = Atomics.load(this.ctrl, TAIL) >>> 0;
    if (head === tail) return null;
    const w = this.copyOut(tail, 4);
    const word = (w[0] | (w[1] << 8) | (w[2] << 16) | (w[3] << 24)) >>> 0;
    const len = word & 0xffffff;
    const kind = word >>> 24;
    const need = 4 + Math.ceil(len / 4) * 4;
    if (kind > STATUS || need > ((head - tail) >>> 0)) {
      Atomics.store(this.ctrl, TAIL, head | 0);
      return null;
    }
    const bytes = this.copyOut((tail + 4) >>> 0, len);
    Atomics.store(this.ctrl, TAIL, (tail + need) | 0);
    return { kind, bytes };
  }
}
