"""Moves records from a source to a sink. class NotAClass: pass"""

from __future__ import annotations

import asyncio
import logging
from collections.abc import AsyncIterator, Awaitable, Callable
from dataclasses import dataclass, field
from functools import cached_property, wraps
from typing import Protocol, overload

logger = logging.getLogger(__name__)

DEFAULT_BATCH_SIZE = 500
MAX_ATTEMPTS: int = 5

type Transform[T] = Callable[[T], Awaitable[T | None]]


class PipelineError(Exception):
    """def not_a_function(): ..."""


@dataclass(slots=True, frozen=True)
class Record:
    key: str
    payload: dict[str, object]
    tags: frozenset[str] = field(default_factory=frozenset)

    def with_tag(self, tag: str) -> Record:
        return Record(self.key, self.payload, self.tags | {tag})


class Sink(Protocol):
    async def write(self, batch: list[Record]) -> int: ...

    async def close(self) -> None: ...


def retry(attempts: int = MAX_ATTEMPTS, *, base_delay: float = 0.1):
    def decorate(function):
        @wraps(function)
        async def wrapper(*args, **kwargs):
            for attempt in range(attempts):
                try:
                    return await function(*args, **kwargs)
                except ConnectionError as error:
                    logger.warning("attempt %d failed: %s", attempt + 1, error)
                    await asyncio.sleep(base_delay * 2**attempt)
            raise PipelineError(f"{function.__name__} gave up after {attempts} attempts")

        return wrapper

    return decorate


class Pipeline:
    concurrency = 4

    def __init__(
        self,
        source: AsyncIterator[Record],
        sink: Sink,
        batch_size: int = DEFAULT_BATCH_SIZE,  # tuned for the default sink
    ) -> None:
        self.source = source
        self.sink = sink
        self.batch_size = batch_size
        self._transforms: list[Transform[Record]] = []
        self._written = 0

    def transform(self, function: Transform[Record]) -> Transform[Record]:
        self._transforms.append(function)
        return function

    @cached_property
    def name(self) -> str:
        return " → ".join(t.__name__ for t in self._transforms) or "identity"

    @property
    def written(self) -> int:
        return self._written

    @staticmethod
    def _chunks(records: list[Record], size: int) -> list[list[Record]]:
        return [records[i : i + size] for i in range(0, len(records), size)]

    async def _apply(self, record: Record) -> Record | None:
        current: Record | None = record
        for function in self._transforms:
            if current is None:
                return None
            current = await function(current)
        return current

    @retry(attempts=3)
    async def _flush(self, batch: list[Record]) -> None:
        self._written += await self.sink.write(batch)

    async def run(self) -> int:
        batch: list[Record] = []
        async for record in self.source:
            result = await self._apply(record)
            if result is None:
                continue
            batch.append(result)
            if len(batch) >= self.batch_size:
                await self._flush(batch)
                batch = []
        if batch:
            await self._flush(batch)
        await self.sink.close()
        logger.info("%s wrote %d records", self.name, self._written)
        return self._written


@overload
def parse_tags(raw: str) -> frozenset[str]: ...
@overload
def parse_tags(raw: None) -> None: ...
def parse_tags(raw: str | None) -> frozenset[str] | None:
    if raw is None:
        return None
    return frozenset(tag.strip() for tag in raw.split(",") if tag.strip())


if __name__ == "__main__":
    PROGRAM = "pipeline"
    print(PROGRAM)
