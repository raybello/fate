#!/usr/bin/env python3
"""Static dev server for the web build, with cross-origin isolation.

Serves a directory (default dist/web) with the headers that make
`crossOriginIsolated` true in the page, which SharedArrayBuffer and wasm
threads need (spec 06a section 8 and 9):

    Cross-Origin-Opener-Policy: same-origin
    Cross-Origin-Embedder-Policy: require-corp
    Cross-Origin-Resource-Policy: same-origin

It also sends correct MIME types for .wasm and .js and disables caching.
Standard library only: run it with the system python3, no venv.

Usage: scripts/devserve.py [--dir dist/web] [--port 8080] [--host 127.0.0.1]
       [--no-isolation]   (omit COOP/COEP, to test the non-isolated fallback)
"""

import argparse
import functools
import http.server
import os
import sys

MIME = {
    ".wasm": "application/wasm",
    ".js": "text/javascript",
    ".mjs": "text/javascript",
    ".html": "text/html; charset=utf-8",
    ".json": "application/json",
    ".png": "image/png",
}


class Handler(http.server.SimpleHTTPRequestHandler):
    isolate = True
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, **MIME}

    def end_headers(self):
        if self.isolate:
            self.send_header("Cross-Origin-Opener-Policy", "same-origin")
            self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
            self.send_header("Cross-Origin-Resource-Policy", "same-origin")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def log_message(self, fmt, *args):
        sys.stderr.write("devserve: " + (fmt % args) + "\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--dir", default="dist/web")
    ap.add_argument("--port", type=int, default=8080)
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--no-isolation", action="store_true")
    a = ap.parse_args()
    if not os.path.isdir(a.dir):
        sys.exit(f"devserve: {a.dir} does not exist; run scripts/web-build.sh first")
    Handler.isolate = not a.no_isolation
    handler = functools.partial(Handler, directory=a.dir)
    srv = http.server.ThreadingHTTPServer((a.host, a.port), handler)
    mode = "cross-origin isolated" if Handler.isolate else "NOT isolated"
    print(f"devserve: http://{a.host}:{a.port}/ serving {a.dir} ({mode})", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
