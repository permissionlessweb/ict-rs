#!/usr/bin/env python3
"""Broadcast a dex-quote ack bundle to a loopback Terp node.

The bundle is protobuf messages produced by dex_quote_relay. The signing key
is a hex file and is never printed.
"""

import base64
import json
import sys
import urllib.request
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

SECP256K1_N = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141


def enc_varint(n):
    out = bytearray()
    while True:
        piece = n & 0x7F
        n >>= 7
        if n:
            out.append(piece | 0x80)
        else:
            out.append(piece)
            return bytes(out)


def enc_key(field, wire):
    return enc_varint((field << 3) | wire)


def enc_bytes(field, data):
    return enc_key(field, 2) + enc_varint(len(data)) + data


def enc_string(field, text):
    return enc_bytes(field, text.encode())


def enc_uint(field, n):
    return enc_key(field, 0) + enc_varint(n)


def pubkey_any(compressed):
    return enc_string(1, "/cosmos.crypto.secp256k1.PubKey") + enc_bytes(2, enc_bytes(1, compressed))


def auth_info(pub_any, sequence, gas):
    single = enc_uint(1, 1)
    mode = enc_bytes(1, single)
    info = enc_bytes(1, pub_any) + enc_bytes(2, mode)
    if sequence:
        info += enc_uint(3, sequence)
    coin = enc_string(1, "uterp") + enc_string(2, "20000")
    fee = enc_bytes(1, coin) + enc_uint(2, gas)
    return enc_bytes(1, info) + enc_bytes(2, fee)


def tx_body(messages):
    body = b""
    for message in messages:
        any_msg = enc_string(1, message["type_url"]) + enc_bytes(2, bytes.fromhex(message["value_hex"]))
        body += enc_bytes(1, any_msg)
    body += enc_string(2, "dex-quote ack")
    return body


def sign_doc(body, auth, chain_id, account_number):
    # proto.Marshal omits account_number when it is zero. The chain rebuilds
    # this SignDoc, so a present zero field will not verify.
    document = enc_bytes(1, body) + enc_bytes(2, auth) + enc_string(3, chain_id)
    if account_number:
        document += enc_uint(4, account_number)
    return document


def der_int(buf, index):
    if buf[index] != 0x02:
        raise SystemExit("signature is not DER")
    length = buf[index + 1]
    index += 2
    value = buf[index : index + length]
    return value, index + length


def low_s(signature):
    if signature[0] != 0x30:
        raise SystemExit("signature is not DER")
    index = 2
    if signature[1] & 0x80:
        index = 2 + (signature[1] & 0x7F)
    r, index = der_int(signature, index)
    s, _ = der_int(signature, index)

    def pad(value):
        return value.lstrip(b"\x00").rjust(32, b"\x00")

    r = pad(r)
    s_int = int.from_bytes(pad(s), "big")
    if s_int > SECP256K1_N // 2:
        s_int = SECP256K1_N - s_int
    return r + s_int.to_bytes(32, "big")


def broadcast(rpc, raw):
    attempts = [
        {"jsonrpc": "2.0", "id": 1, "method": "broadcast_tx_sync", "params": [raw.hex()]},
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "broadcast_tx_sync",
            "params": {"tx": base64.b64encode(raw).decode()},
        },
    ]
    last = ""
    for payload in attempts:
        request = urllib.request.Request(
            rpc,
            data=json.dumps(payload).encode(),
            headers={"Content-Type": "application/json"},
        )
        with urllib.request.urlopen(request, timeout=20) as response:
            last = response.read().decode()
        parsed = json.loads(last)
        if "error" in parsed and parsed["error"]:
            continue
        result = parsed.get("result") or {}
        if "code" in result or "hash" in result:
            return parsed
    return json.loads(last)


def main():
    bundle_path, key_path, chain_id, account, sequence, rpc = sys.argv[1:7]
    bundle = json.load(open(bundle_path))
    key_hex = "".join(ch for ch in open(key_path).read() if ch in "0123456789abcdefABCDEF")
    private = ec.derive_private_key(int(key_hex, 16), ec.SECP256K1())
    public = private.public_key().public_bytes(Encoding.X962, PublicFormat.CompressedPoint)
    body = tx_body(bundle["messages"])
    auth = auth_info(pubkey_any(public), int(sequence), 800000)
    document = sign_doc(body, auth, chain_id, int(account))
    signature = low_s(private.sign(document, ec.ECDSA(hashes.SHA256())))
    raw = enc_bytes(1, body) + enc_bytes(2, auth) + enc_bytes(3, signature)
    parsed = broadcast(rpc, raw)
    result = parsed.get("result") or {}
    print("ack_code", result.get("code"))
    print("ack_hash", result.get("hash"))
    log = result.get("log") or parsed.get("error") or ""
    print("ack_log", str(log)[:500])
    if result.get("code") not in (0, "0", None) or parsed.get("error"):
        if result.get("code") not in (0, "0"):
            raise SystemExit(1)


if __name__ == "__main__":
    main()
