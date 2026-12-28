(tools) => {
  const entry = ({ name, description, arguments: args }) => {
    const method = /^[a-zA-Z_$][\w$]*$/.test(name)
      ? `tools.${name}`
      : `tools[${JSON.stringify(name)}]`;
    const signature = `${method}({${args}})`;
    const summary = description?.trim().split(/(?<=\.)\s|\n/, 1)[0];
    return Object.freeze({ name, description: summary, signature });
  };
  const entries = tools.map(entry);
  globalThis.ALL_TOOLS = Object.freeze(entries.map(({ name }) => name));
  globalThis.api = (query = "") => {
    if (typeof query !== "string")
      throw new TypeError("Expected a search string");
    const search = query.trim().toLowerCase();
    if (!search) return entries.slice();
    const terms = search.split(/\s+/);
    const rank = ({ name, description }) => {
      const key = name.toLowerCase();
      if (key === search) return 5;
      if (key.startsWith(search)) return 4;
      if (terms.every((term) => key.includes(term))) return 3;
      const body = description?.toLowerCase();
      const inName = (term) => key.includes(term);
      if (!terms.every((term) => inName(term) || body?.includes(term)))
        return 0;
      return terms.some(inName) ? 2 : 1;
    };
    return tools
      .map((tool, i) => ({ item: entries[i], score: rank(tool) }))
      .filter(({ score }) => score)
      .sort((a, b) => b.score - a.score)
      .map(({ item }) => item);
  };
};
