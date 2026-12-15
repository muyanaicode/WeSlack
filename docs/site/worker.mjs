const RELEASE_TAG = "v0.3.0";
const GITHUB_REPO = "https://github.com/muyanaicode/WeSlack";
const MACOS_DOWNLOAD_URL = `${GITHUB_REPO}/releases/download/${RELEASE_TAG}/WeSlack-0.3.0-macos-universal.dmg`;

function withSecurityHeaders(response, pathname) {
  const headers = new Headers(response.headers);
  headers.set("Strict-Transport-Security", "max-age=31536000; includeSubDomains");
  headers.set("X-Content-Type-Options", "nosniff");
  headers.set("Referrer-Policy", "strict-origin-when-cross-origin");
  headers.set("X-Frame-Options", "DENY");
  if (pathname === "/llms.txt") {
    headers.set("Content-Type", "text/plain; charset=utf-8");
  }
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const { pathname } = url;

    if (pathname === "/api/health") {
      return withSecurityHeaders(
        Response.json({
          ok: true,
          service: "weslack-paibaowork",
          domain: "weslack.paibaowork.com",
          release_tag: RELEASE_TAG,
          github: GITHUB_REPO,
          download: "/download/macos",
        }),
        pathname,
      );
    }

    if (pathname === "/download/macos") {
      return new Response(null, {
        status: 302,
        headers: {
          Location: MACOS_DOWNLOAD_URL,
          "Cache-Control": "public, max-age=300",
        },
      });
    }

    if (pathname === "/github") {
      return new Response(null, {
        status: 302,
        headers: {
          Location: GITHUB_REPO,
          "Cache-Control": "public, max-age=300",
        },
      });
    }

    const assetResp = await env.ASSETS.fetch(request);
    return withSecurityHeaders(assetResp, pathname);
  },
};
