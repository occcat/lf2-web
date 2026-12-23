// Reliable ordered JSON over UDP for the native adapter. Independent directions
// acknowledge each datagram, so only missing messages need to be repeated.
export const MAX_DATAGRAM = 1232;
export class Ordered {
  pending = new Map();
  reorder = new Map();
  sent = 0;
  received = 0;
  constructor(id, write, deliver, close) {
    Object.assign(this, {id, write, deliver, close});
  }
  send(data) {
    const packet = JSON.stringify({id: this.id, seq: ++this.sent, data});
    if (Buffer.byteLength(packet) > MAX_DATAGRAM || this.pending.size >= 96) return this.close();
    this.pending.set(this.sent, {packet, last: Date.now(), tries: 1});
    this.write(packet);
  }
  receive(message) {
    if (message?.id !== this.id) return;
    if (Number.isSafeInteger(message.ack)) {
      this.pending.delete(message.ack);
      return;
    }
    const {seq, data} = message;
    if (!Number.isSafeInteger(seq) || seq < 1 || seq > this.received + 96 || !data) return;
    this.write(JSON.stringify({id: this.id, ack: seq}));
    if (seq <= this.received || this.reorder.has(seq)) return;
    this.reorder.set(seq, data);
    while (this.reorder.has(this.received + 1)) {
      const item = this.reorder.get(++this.received);
      this.reorder.delete(this.received);
      this.deliver(item);
    }
  }
  tick(now) {
    for (const packet of this.pending.values()) {
      if (now - packet.last < Math.min(1000, packet.tries * 100)) continue;
      if (packet.tries >= 12) return this.close();
      packet.tries++;
      packet.last = now;
      this.write(packet.packet);
    }
  }
}
