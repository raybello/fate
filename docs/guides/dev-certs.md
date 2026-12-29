# Dev certificates for WebTransport

WebTransport always runs over TLS 1.3. In production the server has a
certificate from Let's Encrypt (FATE-65). In dev, the client pins the
SHA-256 of a self-signed certificate instead, through
[`serverCertificateHashes`](https://www.w3.org/TR/webtransport/#dom-webtransportoptions-servercertificatehashes)
in the browser or `ClientOptions::cert_hashes` natively. Browsers accept a
pinned certificate only if:

- it uses ECDSA with P-256;
- it is valid for 14 days or less, and valid now.

## Make one

```sh
tools/dev/certs.sh
```

This writes `tools/dev/certs/cert.pem` and `key.pem` (git-ignored), valid for
14 days, and prints the hash:

```text
wrote …/tools/dev/certs/cert.pem and …/tools/dev/certs/key.pem (valid 14 days)
SHA-256: 07:ef:aa:59:f9:52:57:9c:53:df:27:a2:17:d8:9a:9a:9c:89:9a:76:dd:79:7f:c3:07:5b:19:30:f4:65:97:2e
```

Start the dev server with it. The server prints the same hash:

```sh
cargo run -p fate-transport --bin fate-dev-server -- \
  --cert tools/dev/certs/cert.pem --key tools/dev/certs/key.pem
```

Without `--cert` and `--key`, the server makes a fresh certificate each run.
That is fine for tests and the native dev client, which take the hash as it
is printed. A browser tab would need the new hash every time.

## When it expires

After 14 days the handshake fails with a certificate error. Run
`tools/dev/certs.sh` again and use the new hash.
