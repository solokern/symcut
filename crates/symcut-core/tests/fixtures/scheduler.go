// Package scheduler runs jobs at fixed intervals. func NotAFunction() {}
package scheduler

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"time"
)

const DefaultInterval = 30 * time.Second

const (
	StateIdle State = iota
	StateRunning
	StateStopped
	maxBackoff = 5 * time.Minute
)

var ErrStopped = errors.New("scheduler: stopped")

var (
	defaultClock Clock = systemClock{}
	registry           = map[string]Job{}
)

// State is where the scheduler is in its life.
type State uint8

func (s State) String() string {
	switch s {
	case StateIdle:
		return "idle"
	case StateRunning:
		return "running"
	default:
		return fmt.Sprintf("stopped {%d}", uint8(s))
	}
}

type (
	// Job does the work.
	Job func(ctx context.Context) error

	// Clock can be replaced in tests.
	Clock interface {
		Now() time.Time
		After(d time.Duration) <-chan time.Time
	}

	systemClock struct{}
)

func (systemClock) Now() time.Time                         { return time.Now() }
func (systemClock) After(d time.Duration) <-chan time.Time { return time.After(d) }

// Scheduler owns the goroutines it starts.
type Scheduler struct {
	mu       sync.Mutex
	jobs     map[string]*entry
	state    State
	clock    Clock
	wait     sync.WaitGroup
	cancel   context.CancelFunc
	onError  func(name string, err error)
	interval time.Duration
}

type entry struct {
	name     string
	job      Job
	failures int
}

// Option changes how a Scheduler behaves.
type Option func(*Scheduler)

func WithClock(clock Clock) Option {
	return func(s *Scheduler) { s.clock = clock }
}

func WithErrorHandler(handler func(name string, err error)) Option {
	return func(s *Scheduler) {
		s.onError = handler
	}
}

func New(interval time.Duration, options ...Option) *Scheduler {
	s := &Scheduler{
		jobs:     make(map[string]*entry),
		clock:    defaultClock,
		interval: interval,
		onError:  func(string, error) {},
	}
	for _, option := range options {
		option(s)
	}
	return s
}

func (s *Scheduler) Register(name string, job Job) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state == StateStopped {
		return ErrStopped
	}
	if _, exists := s.jobs[name]; exists {
		return fmt.Errorf("scheduler: job %q is registered already", name)
	}
	s.jobs[name] = &entry{name: name, job: job}
	return nil
}

func (s *Scheduler) Start(ctx context.Context) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state != StateIdle {
		return fmt.Errorf("scheduler: cannot start while %s", s.state)
	}
	ctx, s.cancel = context.WithCancel(ctx)
	s.state = StateRunning
	for _, e := range s.jobs {
		s.wait.Add(1)
		go s.loop(ctx, e)
	}
	return nil
}

func (s *Scheduler) Stop() {
	s.mu.Lock()
	if s.cancel != nil {
		s.cancel()
	}
	s.state = StateStopped
	s.mu.Unlock()
	s.wait.Wait()
}

func (s *Scheduler) loop(ctx context.Context, e *entry) {
	defer s.wait.Done()
	for {
		select {
		case <-ctx.Done():
			return
		case <-s.clock.After(s.delay(e)):
			if err := e.job(ctx); err != nil {
				e.failures++
				s.onError(e.name, err)
				continue
			}
			e.failures = 0
		}
	}
}

func (s *Scheduler) delay(e *entry) time.Duration {
	delay := s.interval << min(e.failures, 6)
	return min(delay, maxBackoff)
}

// Cache remembers results by key.
type Cache[K comparable, V any] struct {
	values map[K]V
}

func (c *Cache[K, V]) Get(key K) (value V, ok bool) {
	value, ok = c.values[key]
	return value, ok
}

func Map[T, U any](items []T, convert func(T) U) []U {
	converted := make([]U, 0, len(items))
	for _, item := range items {
		converted = append(converted, convert(item))
	}
	return converted
}
