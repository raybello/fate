#!/usr/bin/env python3
"""Puts function names back into a web panic stack (FATE-132).

The served wasm has no name section, so browser stacks show
`wasm-function[N]`. `scripts/wasm-bindgen.sh` keeps the named copy,
`fate_client_web_bg.names.wasm` (a CI and docs-deploy artefact), with the
same function indices. This reads its name section and rewrites each
`wasm-function[N]` in the stack as `<name> (wasm-function[N])`.

    scripts/wasm-symbolicate.py fate_client_web_bg.names.wasm < stack.txt
"""

import re
import sys


def leb(b: bytes, i: int) -> tuple[int, int]:
    """Reads an unsigned LEB128 at `i`; returns (value, next index)."""
    r = s = 0
    while True:
        c = b[i]
        i += 1
        r |= (c & 0x7F) << s
        s += 7
        if c < 0x80:
            return r, i


def function_names(path: str) -> dict[int, str]:
    """Function index -> name, from the module's `name` custom section."""
    b = open(path, "rb").read()
    if b[:4] != b"\0asm":
        sys.exit(f"{path}: not a wasm module")
    i = 8
    while i < len(b):
        sid = b[i]
        n, j = leb(b, i + 1)
        end = j + n
        if sid == 0:
            ln, k = leb(b, j)
            if b[k : k + ln] == b"name":
                k += ln
                while k < end:
                    sub = b[k]
                    size, k = leb(b, k + 1)
                    if sub == 1:
                        count, m = leb(b, k)
                        names = {}
                        for _ in range(count):
                            idx, m = leb(b, m)
                            ln2, m = leb(b, m)
                            names[idx] = b[m : m + ln2].decode("utf-8", "replace")
                            m += ln2
                        return names
                    k += size
        i = end
    sys.exit(f"{path}: no function names (use the .names.wasm copy)")


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    names = function_names(sys.argv[1])

    def sub(m: re.Match) -> str:
        n = int(m.group(1))
        return f"{names.get(n, '?')} ({m.group(0)})"

    for line in sys.stdin:
        sys.stdout.write(re.sub(r"wasm-function\[(\d+)\]", sub, line))


if __name__ == "__main__":
    main()
