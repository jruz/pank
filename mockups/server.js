import { watch } from "node:fs";

const asset = (name) => () =>
  new Response(Bun.file(import.meta.dir + "/" + name));

const server = Bun.serve({
  hostname: "0.0.0.0",
  port: 4321,
  development: false,
  routes: {
    "/": asset("index.html"),
    "/page.js": asset("page.js"),
    "/style.css": asset("style.css"),
  },
  fetch(request, server) {
    if (new URL(request.url).pathname === "/reload" && server.upgrade(request))
      return;
    return new Response("Not found", { status: 404 });
  },
  websocket: {
    open(socket) {
      socket.subscribe("reload");
    },
    message() {},
  },
});

watch(import.meta.dir, () => server.publish("reload", "reload"));
console.log(`http://127.0.0.1:${server.port}`);
