#!/usr/bin/env python3
"""Latencia de detección de agentes.

Uso: python3 scripts/agent_latency.py FAKE_LOG WATCH_LOG [PANE]

FAKE_LOG  : líneas "epoch_ms estado" que escribe fake_agent.py --log
WATCH_LOG : líneas "epoch_ms pane estado" que escribe `hw-test.sh watch-agents`

Para cada transición del agente falso busca el primer cambio de Heavyweight al
mismo estado después de ella e informa la latencia (ms). Una transición sin
detección en 10 s cuenta como perdida.
"""

import statistics
import sys


def read(path, cols):
    rows = []
    with open(path) as f:
        for line in f:
            parts = line.split()
            if len(parts) == cols:
                rows.append(parts)
    return rows


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    fake = [(int(t), s) for t, s in read(sys.argv[1], 2)]
    watch = [(int(t), p, s) for t, p, s in read(sys.argv[2], 3)]
    pane = sys.argv[3] if len(sys.argv) > 3 else None
    if pane:
        watch = [w for w in watch if w[1] == pane]
    lat, missed = [], []
    for t, st in fake:
        hit = next((wt for wt, _, ws in watch if wt >= t and ws == st), None)
        if hit is None or hit - t > 10_000:
            missed.append((t, st))
        else:
            lat.append((st, hit - t))
    by = {}
    for st, ms in lat:
        by.setdefault(st, []).append(ms)
    print(f"transiciones: {len(fake)}  detectadas: {len(lat)}  perdidas: {len(missed)}")
    for st, v in sorted(by.items()):
        v.sort()
        p95 = v[min(len(v) - 1, int(len(v) * 0.95))]
        print(f"  {st:8} n={len(v):3}  mediana={statistics.median(v):6.0f} ms  p95={p95:6.0f} ms  max={max(v):6.0f} ms")
    for t, st in missed[:10]:
        print(f"  PERDIDA: {st} en {t}")
    return 0 if not missed else 1


if __name__ == "__main__":
    sys.exit(main())
