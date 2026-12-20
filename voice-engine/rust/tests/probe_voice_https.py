"""Private loopback TLS: production rejects a temporary CA; only a test client trusts it."""

import argparse
import datetime as dt
from http.server import BaseHTTPRequestHandler, HTTPServer
import ipaddress
import os
from pathlib import Path
import socket
import ssl
import subprocess
import tempfile
import threading

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

from probe_voice_access import require
from probe_voice_cloud import daemon
from probe_voice_latency import call


def context(root):
    now = dt.datetime.now(dt.timezone.utc)
    ca = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Mot ephemeral voice test CA")])
    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    leaf = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    common = (x509.CertificateBuilder().issuer_name(ca)
              .not_valid_before(now - dt.timedelta(minutes=5))
              .not_valid_after(now + dt.timedelta(hours=1)))
    issuer = (common.subject_name(ca).serial_number(x509.random_serial_number())
              .public_key(key.public_key())
              .add_extension(x509.BasicConstraints(ca=True, path_length=0), critical=True)
              .sign(key, hashes.SHA256()))
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "localhost")])
    cert = (common.subject_name(name).serial_number(x509.random_serial_number())
            .public_key(leaf.public_key())
            .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
            .add_extension(x509.SubjectAlternativeName([x509.DNSName("localhost"),
                           x509.IPAddress(ipaddress.ip_address("127.0.0.1"))]), critical=False)
            .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), critical=False)
            .sign(key, hashes.SHA256()))
    pem = serialization.Encoding.PEM
    (root / "ca.der").write_bytes(issuer.public_bytes(serialization.Encoding.DER))
    (root / "server.pem").write_bytes(cert.public_bytes(pem) + issuer.public_bytes(pem))
    (root / "key.pem").write_bytes(leaf.private_bytes(
        pem, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.load_cert_chain(root / "server.pem", root / "key.pem")
    return ctx


def run(args, root):
    tls = context(root)
    hellos, requests = [], []

    class Server(HTTPServer):
        def get_request(self):
            conn, addr = super().get_request()
            conn.settimeout(5)
            try:
                hellos.append(conn.recv(1, socket.MSG_PEEK) == bytes([22]))
                return tls.wrap_socket(conn, server_side=True), addr
            except OSError:
                conn.close()
                raise

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            requests.append(self.path)
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(200)
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"ok")

    with daemon(args.exe, args.bundle) as client, Server(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            url = f"https://127.0.0.1:{server.server_port}/v1"
            call(client, "config", {"tts": {"provider": "cloud", "cloud_base_url": url}})
            try:
                call(client, "tts/synthesize", {"text": "证书校验测试"})
            except RuntimeError as e:
                require("cloud_tts_http_failed" in str(e), "unexpected synthesis error")
                if "no TLS backend" in str(e):
                    print("no TLS backend configured")
            else:
                raise RuntimeError("accepted untrusted certificate")
            require(hellos == [True] and not requests, "missing TLS ClientHello or untrusted request sent")
            print("PASS production daemon initiated TLS, rejected private CA before HTTP")
            if args.test_exe:
                env = dict(os.environ, MOT_TEST_TLS_CA=str(root / "ca.der"),
                           MOT_TEST_TLS_PORT=str(server.server_port))
                subprocess.run([args.test_exe.resolve(strict=True), "--exact", "--ignored",
                                "cloud_voice::tests::trusted_loopback_certificate"],
                               env=env, check=True, timeout=15)
                require(hellos == [True, True, True] and requests == ["/auto", "/cloud"],
                        "expected one HTTPS POST from each isolated client policy")
                print("PASS test-only CA: verified HTTPS for both policies")
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="mot-voice-tls-",
                                     dir="C:/Users/Public/nas_home/AI/GameEditor/linshi") as scratch:
        run(args, Path(scratch))
