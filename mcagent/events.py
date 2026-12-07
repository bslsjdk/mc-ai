"""A tiny synchronous event bus used to fan packets out to listeners."""

from __future__ import annotations

import logging
from collections import defaultdict
from typing import Callable, DefaultDict

log = logging.getLogger("mcagent.events")


class EventBus:
    def __init__(self) -> None:
        self._handlers: DefaultDict[str, list[Callable]] = defaultdict(list)

    def on(self, event: str, handler: Callable) -> Callable:
        self._handlers[event].append(handler)
        return handler

    def off(self, event: str, handler: Callable) -> None:
        if handler in self._handlers.get(event, []):
            self._handlers[event].remove(handler)

    def emit(self, event: str, *args, **kwargs) -> None:
        for handler in list(self._handlers.get(event, [])):
            try:
                result = handler(*args, **kwargs)
                if hasattr(result, "__await__"):
                    log.warning("async handler %r used with sync emit for %s", handler, event)
            except Exception:  # a broken listener must never kill the connection
                log.exception("event handler for %s failed", event)
