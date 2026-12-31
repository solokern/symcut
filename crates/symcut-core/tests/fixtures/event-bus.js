"use strict";

const { randomUUID } = require("node:crypto");
const EventEmitter = require("node:events");

const MAX_LISTENERS = 50;

class EventBus extends EventEmitter {
  #history = [];
  static shared = new EventBus();

  constructor({ historySize = 100 } = {}) {
    super();
    this.historySize = historySize;
    this.setMaxListeners(MAX_LISTENERS);
  }

  get size() {
    return this.#history.length;
  }

  publish(topic, payload) {
    const event = { id: randomUUID(), topic, payload, at: Date.now() };
    this.#history.push(event);
    if (this.#history.length > this.historySize) {
      this.#history.shift();
    }
    this.emit(topic, event);
    return event;
  }

  async *replay(topic) {
    for (const event of this.#history) {
      if (event.topic === topic) yield event;
    }
  }

  onFailure = (error) => {
    this.publish("bus.failure", { message: String(error) });
  };
}

function debounce(fn, wait) {
  let timer = null;
  function run(...args) {
    timer = null;
    fn(...args);
  }
  return (...args) => {
    clearTimeout(timer);
    timer = setTimeout(run, wait, ...args);
  };
}

const once = (fn) => {
  let called = false;
  let result;
  return (...args) => {
    if (!called) {
      called = true;
      result = fn(...args);
    }
    return result;
  };
};

const handlers = {
  created: (event) => event.id,
  removed(event) {
    return event.id;
  },
};

EventBus.prototype.clear = function clear() {
  this.removeAllListeners();
};

exports.createBus = function (options) {
  return new EventBus(options);
};

module.exports = { ...exports, EventBus, debounce, once, handlers };
