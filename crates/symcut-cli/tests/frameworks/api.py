from fastapi import APIRouter, Depends

router = APIRouter()
API_KEY = "hunter2"


@dataclass(frozen=True)
class Item:
    """An item."""

    name: str
    price: float = 9.99
    token: str = "hunter2"
    _cache: dict[str, int] = field(default_factory=dict)

    @property
    def label(self) -> str:
        return self.name

    @cached_property
    def slug(self) -> str:
        return self.name.lower()

    @staticmethod
    def parse(raw: str) -> "Item":
        return Item(raw)

    @classmethod
    def empty(cls) -> "Item":
        return cls("")


@router.get("/items/{item_id}", response_model=Item, dependencies=[Depends(auth)], tags=["items", "public", "stable", "v2"], summary="Read one item")
@limiter.limit("5/minute")
async def read_item(item_id: int, user: User = Depends(current_user)) -> Item:
    return await store.read(item_id)


@app.route("/health")
def health():
    return "ok"


@overload
def pick(x: int) -> int: ...
