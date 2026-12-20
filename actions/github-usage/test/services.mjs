// The services outside this machine that a job's action reaches, each writing down every
// request it is sent: the npm registry the release publishes to, GitHub's API and the
// Actions artifact service. Whatever is asked of any other host arrives here too, because
// the job runs with this as its proxy.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { createServer as createSecureServer } from "node:https";
import { connect } from "node:net";
import { inflateRawSync } from "node:zlib";
import { generate } from "selfsigned";

export const SIGNATURE = "stand-in-signature";
const NPM = "registry.npmjs.org";
// npm's own registry is only ever asked over TLS, so it stands in under a certificate of its name.
const npm = await generate([{ name: "commonName", value: NPM }], {
  extensions: [{ name: "subjectAltName", altNames: [{ type: 2, value: NPM }] }],
});
const TWIRP = "/twirp/github.actions.results.api.v1.ArtifactService/";

/** The files of a zip archive by name, read from its directory as any reader does. */
export function unzipped(archive) {
  const end = archive.lastIndexOf(Buffer.from("PK\x05\x06"));
  const files = {};
  let at = archive.readUInt32LE(end + 16);
  for (let left = archive.readUInt16LE(end + 10); left > 0; left -= 1) {
    const [method, size] = [archive.readUInt16LE(at + 10), archive.readUInt32LE(at + 20)];
    const [name, extra, comment] = [28, 30, 32].map((field) => archive.readUInt16LE(at + field));
    const local = archive.readUInt32LE(at + 42);
    const from = local + 30 + archive.readUInt16LE(local + 26) + archive.readUInt16LE(local + 28);
    const held = archive.subarray(from, from + size);
    files[archive.toString("utf8", at + 46, at + 46 + name)] = method === 8 ? inflateRawSync(held) : held;
    at += 46 + name + extra + comment;
  }
  return files;
}

async function body(request) {
  const parts = [];
  for await (const part of request) parts.push(part);
  return Buffer.concat(parts);
}

/**
 * Starts the services. The registry serves the one package of `release`, or the `status` and
 * `content` that `breaks` gives for a path it is asked for.
 */
export async function services(release, breaks) {
  const asked = { github: [], elsewhere: [], registry: [], artifacts: [] };
  const blocks = new Map();
  const artifacts = [];
  let origin;

  const registry = (path, answer) => {
    const broken = breaks(path);
    if (broken) return answer(broken.status ?? 200, broken.content);
    if (path === `/npm/${release.name}/${release.version}`) {
      const integrity = `sha512-${createHash("sha512").update(release.packed).digest("base64")}`;
      return answer(200, { dist: { tarball: `${origin}/npm/package.tgz`, integrity } });
    }
    return path === "/npm/package.tgz" ? answer(200, release.packed) : answer(404, { error: "not found" });
  };
  // The service's documented shapes: JSON over Twirp, and Azure's block-blob upload.
  const twirp = (method, sent, request, answer) => {
    const asking = JSON.parse(sent);
    if (method === "CreateArtifact") {
      artifacts.push({ created: asking, authorization: request.headers.authorization });
      const url = `${origin}/blob/artifacts/${artifacts.length - 1}.zip?sig=${SIGNATURE}`;
      return answer(200, { ok: true, signed_upload_url: url });
    }
    if (method !== "FinalizeArtifact") return answer(404, { msg: `no method ${method}` });
    artifacts.at(-1).finalized = asking;
    return answer(200, { ok: true, artifact_id: "7" });
  };
  const blob = (url, sent, answer) => {
    if (url.searchParams.get("sig") !== SIGNATURE) return answer(403, "");
    if (url.searchParams.get("comp") === "block") blocks.set(url.searchParams.get("blockid"), sent);
    else {
      const listed = [...sent.toString("utf8").matchAll(/<Latest>([^<]+)<\/Latest>/g)].map(([, id]) => id);
      artifacts.at(-1).archive = Buffer.concat(listed.map((id) => blocks.get(id)));
    }
    return answer(201, "");
  };

  const server = createServer(async (request, response) => {
    const sent = await body(request);
    const answer = (status, content) => {
      const raw = Buffer.isBuffer(content) || typeof content === "string";
      response.writeHead(status, raw ? {} : { "content-type": "application/json" });
      response.end(raw ? content : JSON.stringify(content));
    };
    const said = `${request.method} ${request.url}`;
    const url = new URL(request.url, origin);
    if (url.origin !== origin) {
      asked.elsewhere.push(said);
      return answer(502, "");
    }
    const path = url.pathname;
    if (path.startsWith("/npm/")) {
      asked.registry.push(`${new URL(`http://${request.headers.host}`).hostname} ${said}`);
      return registry(path, answer);
    }
    if (path.startsWith(TWIRP) || path.startsWith("/blob/")) {
      asked.artifacts.push(said);
      return path.startsWith(TWIRP)
        ? twirp(path.slice(TWIRP.length), sent, request, answer)
        : blob(url, sent, answer);
    }
    asked.github.push(said);
    return answer(200, {});
  });
  // What npm's registry serves at its root is what a mirror serves under /npm/.
  const secure = createSecureServer({ key: npm.private, cert: npm.cert }, (request, response) => {
    request.url = `/npm${request.url}`;
    server.emit("request", request, response);
  });
  await new Promise((listening) => secure.listen(0, "127.0.0.1", listening));
  server.on("connect", (request, socket) => {
    if (request.url === `${NPM}:443`) {
      const through = connect(secure.address().port, "127.0.0.1", () => {
        socket.write("HTTP/1.1 200 Connection Established\r\n\r\n");
        socket.pipe(through).pipe(socket);
      });
      socket.on("error", () => through.destroy());
      through.on("error", () => socket.destroy());
      return;
    }
    asked.elsewhere.push(`CONNECT ${request.url}`);
    socket.end("HTTP/1.1 502 Bad Gateway\r\n\r\n");
  });
  await new Promise((listening) => server.listen(0, "127.0.0.1", listening));
  origin = `http://127.0.0.1:${server.address().port}`;
  return {
    origin,
    asked,
    artifacts,
    certificate: npm.cert,
    stop: () =>
      Promise.all(
        [secure, server].map((one) => {
          one.closeAllConnections();
          return new Promise((stopped) => one.close(stopped));
        }),
      ),
  };
}
