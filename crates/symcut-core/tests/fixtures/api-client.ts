import { setTimeout as sleep } from "node:timers/promises";

export { HttpError } from "./errors";
export type { Json } from "./json";

export type Method = "GET" | "POST" | "PUT" | "DELETE";

export interface RequestOptions<TBody = unknown> {
  method?: Method;
  body?: TBody;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  onRetry?(attempt: number, error: Error): void;
}

export interface Page<T> {
  items: T[];
  nextCursor: string | null;
}

export enum RetryPolicy {
  Never,
  Idempotent,
  Always,
}

const DEFAULT_TIMEOUT_MS = 10_000;
export const RETRYABLE_STATUS = new Set([408, 425, 429, 500, 502, 503, 504]);

export const userSchema = z.object({ id: z.string(), name: z.string() });

declare module "fastify" {
  interface FastifyRequest {
    user: string;
  }
}

export abstract class Transport {
  abstract send(url: string, init: RequestInit): Promise<Response>;

  protected log(message: string): void {
    console.debug(`[transport] ${message} class Fake { run() {} }`);
  }
}

export class FetchTransport extends Transport {
  async send(url: string, init: RequestInit): Promise<Response> {
    this.log(`${init.method ?? "GET"} ${url}`);
    return fetch(url, init);
  }
}

/** Talks to the API. function notAFunction() {} */
export class ApiClient {
  static #instances = 0;

  readonly baseUrl: URL;
  private readonly transport: Transport;
  private inFlight = new Map<string, Promise<unknown>>();

  constructor(
    baseUrl: string,
    transport: Transport = new FetchTransport(),
    private readonly policy: RetryPolicy = RetryPolicy.Idempotent,
  ) {
    this.baseUrl = new URL(baseUrl);
    this.transport = transport;
    ApiClient.#instances += 1;
  }

  static get instances(): number {
    return ApiClient.#instances;
  }

  async request<TResult, TBody = unknown>(
    path: string,
    options: RequestOptions<TBody> = {},
  ): Promise<TResult> {
    const method = options.method ?? "GET";
    const key = `${method} ${path}`;
    const pending = this.inFlight.get(key);
    if (method === "GET" && pending) {
      return pending as Promise<TResult>;
    }
    const run = this.attempt<TResult, TBody>(path, method, options).finally(() => {
      this.inFlight.delete(key);
    });
    this.inFlight.set(key, run);
    return run;
  }

  async *paginate<T>(path: string, limit = 100): AsyncGenerator<T, void, undefined> {
    let cursor: string | null = null;
    do {
      const query = new URLSearchParams({ limit: String(limit) });
      if (cursor) query.set("cursor", cursor);
      const page: Page<T> = await this.request<Page<T>>(`${path}?${query}`);
      yield* page.items;
      cursor = page.nextCursor;
    } while (cursor);
  }

  private canRetry = (method: Method, status: number): boolean => {
    if (this.policy === RetryPolicy.Never) return false;
    if (this.policy === RetryPolicy.Idempotent && method === "POST") return false;
    return RETRYABLE_STATUS.has(status);
  };

  private async attempt<TResult, TBody>(
    path: string,
    method: Method,
    options: RequestOptions<TBody>,
  ): Promise<TResult> {
    let failure: Error | undefined;
    for (let attempt = 0; attempt < 4; attempt += 1) {
      const response = await this.transport.send(new URL(path, this.baseUrl).href, {
        method,
        headers: { "content-type": "application/json", ...options.headers },
        body: options.body === undefined ? undefined : JSON.stringify(options.body),
        signal: options.signal ?? AbortSignal.timeout(DEFAULT_TIMEOUT_MS),
      });
      if (response.ok) return (await response.json()) as TResult;
      failure = new Error(`${method} ${path} failed with ${response.status}`);
      if (!this.canRetry(method, response.status)) break;
      options.onRetry?.(attempt, failure);
      await sleep(backoff(attempt));
    }
    throw failure ?? new Error("unreachable");
  }
}

export function backoff(attempt: number, base = 200): number {
  const jitter = () => Math.random() * base;
  return Math.min(base * 2 ** attempt, 5_000) + jitter();
}

export function parse(input: string): number;
export function parse(input: number): string;
export function parse(input: string | number): string | number {
  return typeof input === "string" ? Number(input) : String(input);
}

export default new ApiClient("https://api.example.com");
