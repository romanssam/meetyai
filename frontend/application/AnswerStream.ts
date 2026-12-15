const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
const maxDelayMs = 260;
const charactersPerSecond = 90;

export class AnswerStream {
  text = "";
  visible = "";
  private cursor = 0;
  private last = 0;
  private deadline = 0;

  append(delta: string, now: number) {
    if (this.visible === this.text) this.last = now;
    this.text += delta;
    this.deadline = now + maxDelayMs;
  }

  advance(now: number, reducedMotion: boolean) {
    if (reducedMotion || now >= this.deadline) return this.finish();
    const remaining = this.text.length - this.cursor;
    const speed = Math.max(charactersPerSecond / 1000, remaining / (this.deadline - this.last));
    this.cursor += Math.max(0, now - this.last) * speed;
    this.last = now;
    const end = Math.ceil(this.cursor);
    if (end >= this.text.length) return this.finish();
    if (end > this.visible.length) {
      const char = graphemes.segment(this.text).containing(end - 1)!;
      this.visible = this.text.slice(0, char.index + char.segment.length);
      if (this.visible === this.text) this.cursor = this.text.length;
    }
    return this.visible;
  }

  finish() {
    this.cursor = this.text.length;
    this.visible = this.text;
    return this.visible;
  }
}
