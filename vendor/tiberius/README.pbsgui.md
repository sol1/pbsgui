# PBSGui certificate inspection patch

Source: tiberius 0.13.0 from crates.io, retaining its MIT and Apache 2.0 licenses.

Adds an optional native-tls certificate validator called on the negotiated TLS
peer's DER certificate before LOGIN7 authentication. An error aborts login.
PBSGui uses it to preview without sending credentials and to pin an explicitly
accepted certificate while allowing untrusted, expired or mismatched identities.
Normal certificate validation remains the default; other TLS backends are unchanged.
