#!/usr/bin/env python3
"""Agente falso que imita la pantalla de Claude Code, para probar Heavyweight sin
gastar cuota de un agente real.

Se lanza con HEAVYWEIGHT_AGENT=claude para que Heavyweight lo detecte como
Claude:

    HEAVYWEIGHT_AGENT=claude python3 scripts/fake_agent.py --cycle working:5,blocked:3,idle:4 --log /tmp/fa.log

Estados:
  working  spinner que se redibuja (~10 fps) con "esc to interrupt"
  blocked  caja de permiso "Do you want to proceed?" con "❯ 1. Yes"
  idle     caja de prompt vacía con "? for shortcuts"

--log escribe una línea "epoch_ms estado" en cada transición (para medir
la latencia de detección con scripts/agent_latency.py).
"""

import argparse
import os
import shutil
import signal
import sys
import time

SPIN = "✻✳✶✢·"


def now_ms() -> int:
    return int(time.time() * 1000)


def size():
    s = shutil.get_terminal_size((100, 30))
    return s.columns, s.lines


def out(s: str) -> None:
    sys.stdout.write(s)
    sys.stdout.flush()


def box(lines, width):
    w = max(20, min(width - 2, 80))
    top = "╭" + "─" * (w - 2) + "╮"
    bot = "╰" + "─" * (w - 2) + "╯"
    body = ["│ " + l[: w - 4].ljust(w - 4) + " │" for l in lines]
    return [top] + body + [bot]


def draw(state: str, t0: float, frame: int, full: bool) -> None:
    cols, rows = size()
    header = [
        "\x1b[38;2;215;119;87m ▐▛███▜▌\x1b[0m   \x1b[1mClaude Code\x1b[0m (falso)",
        "\x1b[38;2;215;119;87m▝▜█████▛▘\x1b[0m  Opus 5.5 · prueba de Heavyweight",
        "\x1b[38;2;215;119;87m  ▘▘ ▝▝  \x1b[0m  ~/Proyectos/vord",
    ]
    if state == "working":
        secs = int(time.time() - t0)
        spinner = f"\x1b[38;2;215;119;87m{SPIN[frame % len(SPIN)]}\x1b[0m Pondering… ({secs}s · ↓ {frame * 7} tokens · esc to interrupt)"
        footer = box([">"], cols) + ["  ⏵⏵ auto mode on (shift+tab to cycle)"]
        if not full:
            # Solo se redibuja la línea del spinner, como hace Claude.
            row = rows - len(footer) - 1
            out(f"\x1b[{row};1H\x1b[2K{spinner}")
            return
        body = ["", "⏺ Leyendo el módulo de pagos…", ""]
        lines = header + body
        pad = rows - len(lines) - len(footer) - 1
        screen = lines + [""] * max(0, pad - 1) + [spinner] + footer
    elif state == "blocked":
        footer = box(
            [
                "Bash command",
                "",
                "  cargo test --workspace",
                "",
                "Do you want to proceed?",
                "❯ 1. Yes",
                "  2. Yes, and don't ask again for cargo test commands",
                "  3. No, and tell Claude what to do differently (esc)",
            ],
            cols,
        )
        lines = header + ["", "⏺ Bash(cargo test --workspace)", "  ⎿  Running…", ""]
        pad = rows - len(lines) - len(footer) - 1
        screen = lines + [""] * max(0, pad) + footer
    else:  # idle
        footer = box([">"], cols) + ["  ? for shortcuts"]
        lines = header + ["", "⏺ Listo. Todos los tests pasan.", ""]
        pad = rows - len(lines) - len(footer) - 1
        screen = lines + [""] * max(0, pad) + footer
    out("\x1b[?2026h\x1b[H\x1b[2J" + "\r\n".join(screen[: rows - 1]) + "\x1b[?2026l")


def stream_tick(t0: float, frame: int, first: int, count: int) -> None:
    """Estado working con salida que hace scroll (--stream), como Claude Code
    (Ink): sube al inicio de la parte dinámica (spinner + caja), la borra,
    escribe las líneas nuevas (que pasan al scrollback) y vuelve a dibujarla."""
    cols, _ = size()
    footer = box([">"], cols) + ["  ⏵⏵ auto mode on (shift+tab to cycle)"]
    secs = int(time.time() - t0)
    spinner = f"\x1b[38;2;215;119;87m{SPIN[frame % len(SPIN)]}\x1b[0m Pondering… ({secs}s · ↓ {frame * 7} tokens · esc to interrupt)"
    buf = ["\x1b[?2026h\r", f"\x1b[{len(footer)}A", "\x1b[J"]
    for n in range(first, first + count):
        buf.append(
            f"  \x1b[2m{n:6d}\x1b[0m \x1b[32m+\x1b[0m fn manejar_{n % 97}(req: &Petición) -> Result<Respuesta, Error> {{ todo!() }}\r\n"
        )
    buf.append(spinner + "\r\n" + "\r\n".join(footer) + "\x1b[?2026l")
    out("".join(buf))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--cycle", default="working:5,blocked:3,idle:4", help="estado:segundos,... (se repite)")
    ap.add_argument("--once", action="store_true", help="recorre el ciclo una vez y termina")
    ap.add_argument("--fps", type=float, default=10.0, help="redibujos por segundo del spinner")
    ap.add_argument("--log", default="", help="archivo de transiciones (epoch_ms estado)")
    ap.add_argument(
        "--stream",
        type=float,
        default=0.0,
        help="en working, líneas por segundo que hacen scroll (llenan el scrollback)",
    )
    a = ap.parse_args()

    plan = []
    for part in a.cycle.split(","):
        st, _, secs = part.partition(":")
        if st not in ("working", "blocked", "idle"):
            print(f"estado inválido: {st}", file=sys.stderr)
            return 2
        plan.append((st, float(secs or 3)))

    logf = open(a.log, "a", buffering=1) if a.log else None
    signal.signal(signal.SIGHUP, lambda *_: sys.exit(0))
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    out("\x1b[?25l")
    streamed = 0
    try:
        while True:
            for st, secs in plan:
                if logf:
                    logf.write(f"{now_ms()} {st}\n")
                t0 = time.time()
                frame = 0
                draw(st, t0, frame, True)
                end = t0 + secs
                due = 0.0
                while time.time() < end:
                    if st == "working":
                        time.sleep(1.0 / a.fps)
                        frame += 1
                        if a.stream > 0:
                            due += a.stream / a.fps
                            count = int(due)
                            due -= count
                            stream_tick(t0, frame, streamed, count)
                            streamed += count
                        else:
                            draw(st, t0, frame, False)
                    else:
                        time.sleep(min(0.2, max(0.0, end - time.time())))
            if a.once:
                break
    except KeyboardInterrupt:
        pass
    finally:
        out("\x1b[?25h\x1b[0m\r\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
