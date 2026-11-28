// Dummy site used by recipes/localhost.json. Start with `bun run site`.
const PORT = Number(process.env.PORT ?? 8787);

const PAGE = `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>web-mcp-poc dummy shop</title>
  </head>
  <body>
    <h1>dummy shop</h1>
    <input id="q" placeholder="search" />
    <button id="search">search</button>
    <p id="status">type a query and press search</p>
    <ul id="list"></ul>
    <script>
      const ITEMS = ["apple", "apricot", "banana", "cherry", "durian"];

      document.querySelector("#search").addEventListener("click", () => {
        const query = document.querySelector("#q").value;
        const status = document.querySelector("#status");
        const list = document.querySelector("#list");

        status.textContent = "loading...";
        list.innerHTML = "";

        setTimeout(() => {
          const hits = ITEMS.filter((name) => name.includes(query));
          list.innerHTML = hits
            .map((name) => '<li class="item" data-name="' + name + '">' + name + "</li>")
            .join("");
          status.textContent = hits.length + " result(s)";
        }, 300);
      });
    </script>
  </body>
</html>`;

Bun.serve({
  hostname: "127.0.0.1",
  port: PORT,
  fetch(request) {
    const url = new URL(request.url);

    if (url.pathname === "/") {
      return new Response(PAGE, {
        headers: { "content-type": "text/html; charset=utf-8" },
      });
    }

    return new Response("not found", { status: 404 });
  },
});

console.log(`dummy site: http://127.0.0.1:${PORT}/`);
