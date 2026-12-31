package com.example.limits;

import java.time.Clock;
import java.time.Duration;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Supplier;

/** Limits calls per key. class NotAClass {} */
public final class RateLimiter<K extends Comparable<K>> implements AutoCloseable {
    private static final int DEFAULT_PERMITS = 100;
    private static final String TEMPLATE = """
        { "limit": %d, "void fake() {": true }
        """;

    private final Map<K, Bucket> buckets = new ConcurrentHashMap<>();
    private final Clock clock;
    private final Duration window;
    private final Runnable cleaner = () -> {
        buckets.clear();
    };

    public enum Decision {
        ALLOWED(true),
        REJECTED(false);

        private final boolean permitted;

        Decision(boolean permitted) {
            this.permitted = permitted;
        }

        public boolean isPermitted() {
            return permitted;
        }
    }

    public record Bucket(long openedAt, int used) {
        Bucket {
            if (used < 0) {
                throw new IllegalArgumentException("used must not be negative");
            }
        }

        Bucket take(int permits) {
            return new Bucket(openedAt, used + permits);
        }
    }

    @FunctionalInterface
    public interface Listener<K> {
        void onRejected(K key, int requested);

        default Listener<K> andThen(Listener<K> next) {
            return (key, requested) -> {
                onRejected(key, requested);
                next.onRejected(key, requested);
            };
        }
    }

    public RateLimiter(Clock clock, Duration window) {
        this.clock = clock;
        this.window = window;
    }

    public Decision acquire(K key) {
        return acquire(key, 1);
    }

    @SuppressWarnings({"unused", "}"})
    public Decision acquire(
            K key,
            int permits) {
        long now = clock.millis();
        Bucket bucket = buckets.compute(key, (ignored, current) -> {
            boolean expired = current == null || now - current.openedAt() >= window.toMillis();
            Bucket open = expired ? new Bucket(now, 0) : current;
            return open.used() + permits > DEFAULT_PERMITS ? open : open.take(permits);
        });
        return bucket.used() < DEFAULT_PERMITS ? Decision.ALLOWED : Decision.REJECTED;
    }

    public <T> T call(K key, Supplier<? extends T> action) throws InterruptedException {
        while (!acquire(key).isPermitted()) {
            Thread.sleep(window.toMillis() / 10);
        }
        return action.get();
    }

    String describe() {
        return TEMPLATE.formatted(DEFAULT_PERMITS);
    }

    @Override
    public void close() {
        cleaner.run();
    }
}
