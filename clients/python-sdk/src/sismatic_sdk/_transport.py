"""Where the server is, and the one request loop every call goes through."""

from __future__ import annotations

import time
from collections.abc import Mapping
from typing import Any
from urllib.parse import quote

import httpx

from .errors import DecodeError, TransportError, Unreachable, api_error

DEFAULT_HOST = "http://127.0.0.1:8080"
IDEMPOTENCY_KEY = "Idempotency-Key"


def parse_host(host: str) -> tuple[str, str | None]:
    """`(base_url, socket_path)` for a host, spelled as `sisctl --host` takes it.

    `http://HOST:PORT`, `HOST:PORT`, `unix:///PATH` and a bare `/PATH` are
    accepted. `https://` is refused: the server speaks plain HTTP, and a client
    that fell back to it silently would be worse than one that says so.
    """
    text = host.strip()
    if not text:
        raise ValueError("the server host is empty")
    if text.startswith("unix://") or text.startswith("/"):
        path = text[len("unix://") :] if text.startswith("unix://") else text
        if not path.startswith("/"):
            raise ValueError(f"{text}: a socket path must be absolute")
        return "http://localhost", path
    if text.startswith("https://"):
        raise ValueError(
            f"{text}: https is not supported; sismatic-server speaks plain HTTP "
            "(use http:// on a trusted network, or a unix:// socket on the same machine)"
        )
    if "://" not in text:
        text = "http://" + text
    url = httpx.URL(text)
    if url.scheme != "http":
        raise ValueError(f"{host}: unsupported scheme {url.scheme!r}; use http:// or unix://")
    if url.path not in ("", "/") or url.query:
        raise ValueError(f"{host}: a server address is a host and port only")
    return text.rstrip("/"), None


def path(*segments: str) -> str:
    """A path whose every segment is percent-encoded on its own, so an id such
    as `Hall A` or `a/b` stays one segment."""
    return "/" + "/".join(quote(s, safe="") for s in segments)


_RETRY_STATUS = {502, 503, 504}


class Transport:
    """One HTTP connection pool, and the retry rule.

    A call is tried up to `attempts` times, and only when a repeat cannot do
    anything twice: a failure to connect is always retried; a broken
    connection, a timeout or a 502/503/504 is retried for a GET and for a
    request carrying an idempotency key (every write sends one); anything
    else is returned at once.
    """

    def __init__(
        self,
        host: str,
        *,
        timeout: float,
        attempts: int,
        backoff: float,
        headers: Mapping[str, str] | None,
        auth: httpx.Auth | None,
        transport: httpx.BaseTransport | None,
    ) -> None:
        base, socket = parse_host(host)
        self.host = host if socket is None else f"unix://{socket}"
        if transport is None:
            # `verify=False` keeps httpx from loading a CA bundle when the
            # transport is built: it would otherwise read one even for a plain
            # HTTP client, and fail where none is installed. Nothing here ever
            # speaks TLS, since `parse_host` refuses `https://`; a caller who
            # puts the server behind a TLS proxy passes their own `transport`.
            transport = httpx.HTTPTransport(uds=socket, verify=False)
        from . import __version__

        self._client = httpx.Client(
            base_url=base,
            timeout=timeout,
            headers={"User-Agent": f"sismatic-sdk/{__version__}", **(headers or {})},
            auth=auth,
            transport=transport,
        )
        self._attempts = max(1, attempts)
        self._backoff = backoff

    def close(self) -> None:
        self._client.close()

    def send(
        self,
        method: str,
        url: str,
        *,
        params: Mapping[str, Any] | None = None,
        json: Any = None,
        key: str | None = None,
    ) -> httpx.Response:
        headers = {IDEMPOTENCY_KEY: key} if key else None
        params = {k: v for k, v in (params or {}).items() if v is not None and v is not False}
        repeatable = method == "GET" or key is not None
        for attempt in range(1, self._attempts + 1):
            last = attempt == self._attempts
            try:
                resp = self._client.request(method, url, params=params, json=json, headers=headers)
            except httpx.ConnectError as e:
                if last:
                    raise Unreachable(
                        f"cannot reach sismatic-server at {self.host}: {e}. "
                        "Is it running, and is the host right?"
                    ) from e
            except httpx.TransportError as e:
                if last or not repeatable:
                    raise TransportError(f"the connection to {self.host} failed: {e}") from e
            else:
                if resp.status_code in _RETRY_STATUS and repeatable and not last:
                    pass
                else:
                    return resp
            time.sleep(self._backoff * 2 ** (attempt - 1))
        raise AssertionError("unreachable")  # pragma: no cover

    def json(self, method: str, url: str, **kwargs: Any) -> Any:
        resp = self.send(method, url, **kwargs)
        raise_for(resp)
        try:
            return resp.json()
        except ValueError as e:
            raise DecodeError(f"{method} {url}: the body is not JSON: {e}") from e


def raise_for(resp: httpx.Response) -> None:
    """Raise the `ApiError` a non-2xx answer stands for."""
    if resp.is_success:
        return
    code = rejection = None
    message = resp.text.strip() or f"the server answered {resp.status_code} with no body"
    try:
        body = resp.json()
    except ValueError:
        body = None
    if isinstance(body, dict):
        message = str(body.get("error", message))
        code = body.get("code")
        rejection = body.get("rejection")
    raise api_error(resp.status_code, message, code, rejection)
