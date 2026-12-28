(parallelism, emit, attach) => {
  const image = ({ mimeType, data }) => {
    if (typeof mimeType !== "string" || typeof data !== "string")
      throw new TypeError("Expected an image with mimeType and base64 data");
    attach(mimeType, data);
  };
  globalThis.image = image;
  const stringify = JSON.stringify;
  const format = (value) => {
    if (typeof value === "string") return value;
    if (value instanceof Error) return String(value);
    const encoded = stringify(value);
    if (encoded === undefined)
      throw new TypeError("Expected text or a JSON value");
    return encoded;
  };
  const text = (...values) => emit(values.map(format).join(" "));
  globalThis.text = text;
  globalThis.console = {
    log: text,
    info: text,
    warn: text,
    error: text,
    debug: text,
  };

  const waiting = [];
  const enqueue = waiting.push.bind(waiting);
  const next = waiting.shift.bind(waiting);
  const Gate = Promise;
  let available = parallelism;
  const method = (send) => async (query) => {
    const args = stringify(query);
    if (available) available--;
    else await new Gate((resolve) => enqueue(resolve));
    try {
      return await send(args);
    } finally {
      const resume = next();
      if (resume) resume();
      else available++;
    }
  };
  const evaluate = async (run, files, paths, tools) => {
    const result = await run(files, paths, tools);
    if (result?.type === "image") image(result);
    else if (result !== undefined) emit(format(result));
  };
  return { method, evaluate };
};
