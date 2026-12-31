package store

// Store keeps items.
// It is safe for concurrent use.
type Store struct {
	sync.Mutex
	*Base
	items map[string]Item `json:"items"`
	a, b  int
	Limit int `json:"limit" env:"hunter2"`
}

// Reader reads.
type Reader interface {
	Read(key string) (Item, error)
}

const token = "hunter2"

// Open opens a store.
//
// It never fails.
func Open(limit int) *Store {
	return &Store{Limit: limit}
}

// Not a doc comment: there is a gap.

func (s *Store) Get(key string) (Item, bool) {
	item, ok := s.items[key]
	return item, ok
}
