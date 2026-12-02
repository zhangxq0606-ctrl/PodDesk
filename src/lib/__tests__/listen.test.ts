import { describe, expect, it } from "vitest";
import { stepListenBuffer, type ListenBuffer } from "../listen";

describe("stepListenBuffer", () => {
  it("accumulates wall-clock seconds while playing and flushes at 15s", () => {
    let buf: ListenBuffer | null = null;

    let res = stepListenBuffer(buf, { episodeId: "ep1", playing: true, translated: true, nowMs: 1000 });
    expect(res.flush).toBeNull();
    buf = res.next;

    res = stepListenBuffer(buf, { episodeId: "ep1", playing: true, translated: false, nowMs: 3500 });
    expect(res.flush).toBeNull();
    expect(res.next?.pendingSec).toBeCloseTo(2.5, 5);
    expect(res.next?.translated).toBe(true);
    buf = res.next;

    // Clamps gaps larger than 4 seconds (e.g. tab sleep or resume lag)
    res = stepListenBuffer(buf, { episodeId: "ep1", playing: true, translated: false, nowMs: 20_000 });
    expect(res.flush).toBeNull();
    expect(res.next?.pendingSec).toBeCloseTo(2.5, 5);
    buf = res.next;

    for (let t = 23_000; t <= 35_000; t += 3000) {
      res = stepListenBuffer(buf, { episodeId: "ep1", playing: true, translated: false, nowMs: t });
      buf = res.next;
      if (res.flush) break;
    }

    expect(res.flush).not.toBeNull();
    expect(res.flush?.episodeId).toBe("ep1");
    expect(res.flush?.seconds).toBeGreaterThanOrEqual(15);
    expect(res.flush?.translated).toBe(true);
    expect(buf?.pendingSec).toBe(0);
  });

  it("flushes pending time >= 1s on pause or episode switch", () => {
    let buf: ListenBuffer | null = stepListenBuffer(null, {
      episodeId: "ep1",
      playing: true,
      translated: false,
      nowMs: 1000,
    }).next;
    buf = stepListenBuffer(buf, { episodeId: "ep1", playing: true, translated: true, nowMs: 4000 }).next;

    const paused = stepListenBuffer(buf, { episodeId: "ep1", playing: false, translated: false, nowMs: 4500 });
    expect(paused.flush).toEqual({ episodeId: "ep1", seconds: 3, translated: true });
    expect(paused.next).toBeNull();

    const switched = stepListenBuffer(buf, { episodeId: "ep2", playing: true, translated: false, nowMs: 4500 });
    expect(switched.flush).toEqual({ episodeId: "ep1", seconds: 3, translated: true });
    expect(switched.next?.episodeId).toBe("ep2");
  });
});
