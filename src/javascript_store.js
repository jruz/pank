(get, set) => {
  const { parse, stringify } = JSON;
  const finite = Number.isFinite;
  const keyOf = (key) => {
    if (typeof key !== "string") throw new TypeError("Expected a string key");
    return key;
  };
  const serializable = (_, value) => {
    switch (typeof value) {
      case "object":
      case "boolean":
      case "string":
        return value;
      case "number":
        if (finite(value)) return value;
    }
    throw new TypeError("store requires a JSON-serializable value");
  };
  globalThis.store = (key, value) =>
    set(keyOf(key), stringify(value, serializable));
  globalThis.load = (key) => {
    const json = get(keyOf(key));
    return json == null ? undefined : parse(json);
  };
};
