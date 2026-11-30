// base-video: an embedded YouTube or Vimeo player.
//
// Props: { url: string (a YouTube watch/share/embed URL or a Vimeo URL),
//          title?: string (accessible title of the player; default "Video"),
//          start?: number (seconds to start at) }
//
// Raw `<iframe>`s are stripped from notes (helia.html is sanitized), so
// embeds go through this widget: it accepts only the two providers, reduces
// the URL to a validated video ID and builds the player URL itself
// (youtube-nocookie.com for YouTube). Anything else keeps the fallback slot,
// a plain link.
//
// The player is loaded on demand: the widget first shows the video's still
// (YouTube's thumbnail; Vimeo gets a plain frame) under a play button, and
// only a click loads the provider's iframe, which then starts playing. A page
// with a video no longer waits on the provider's player to load.

const STYLE_ID = "helia-video-style";
const CSS = `
.helia-video { position: relative; width: 100%; aspect-ratio: 16 / 9; margin: 1em 0; border-radius: var(--helia-radius, 6px); overflow: hidden; background: #000; }
.helia-video iframe { position: absolute; inset: 0; width: 100%; height: 100%; border: 0; }
.helia-video-play { position: absolute; inset: 0; width: 100%; height: 100%; padding: 0; border: 0; cursor: pointer;
  background: #000 center / cover no-repeat; }
.helia-video-play::after { content: ""; position: absolute; left: 50%; top: 50%; width: 4.2em; height: 4.2em;
  margin: -2.1em 0 0 -2.1em; border-radius: 50%; background: rgb(0 0 0 / .62); transition: background .15s; }
.helia-video-play::before { content: ""; position: absolute; left: 50%; top: 50%; z-index: 1; margin: -.8em 0 0 -.45em;
  border-style: solid; border-width: .8em 0 .8em 1.35em; border-color: transparent transparent transparent #fff; }
.helia-video-play:hover::after, .helia-video-play:focus-visible::after { background: rgb(0 0 0 / .85); }
`;

function injectStyle(doc) {
  if (doc.head && !doc.getElementById(STYLE_ID)) {
    const s = doc.createElement("style");
    s.setAttribute("id", STYLE_ID);
    s.textContent = CSS;
    doc.head.appendChild(s);
  }
}

const ID = /^[A-Za-z0-9_-]{6,20}$/;

/** The embed URL for a YouTube or Vimeo `url`, or null. */
export function embedUrl(url, start) {
  let u;
  try {
    u = new URL(String(url));
  } catch (e) {
    return null;
  }
  const host = u.hostname.replace(/^(www\.|m\.)/, "");
  let src = null;
  if (host === "youtube.com" || host === "youtube-nocookie.com") {
    let id = u.searchParams.get("v");
    const m = u.pathname.match(/^\/(?:embed|shorts|live)\/([^/?#]+)/);
    if (!id && m) id = m[1];
    if (id && ID.test(id)) src = "https://www.youtube-nocookie.com/embed/" + id;
  } else if (host === "youtu.be") {
    const id = u.pathname.slice(1).split("/")[0];
    if (ID.test(id)) src = "https://www.youtube-nocookie.com/embed/" + id;
  } else if (host === "vimeo.com" || host === "player.vimeo.com") {
    const m = u.pathname.match(/(\d{5,12})/);
    if (m) src = "https://player.vimeo.com/video/" + m[1];
  }
  if (!src) return null;
  const t = Number(start) || Number(u.searchParams.get("t")) || Number(u.searchParams.get("start")) || 0;
  return t > 0 ? src + (src.includes("vimeo") ? "#t=" + Math.floor(t) + "s" : "?start=" + Math.floor(t)) : src;
}

/** `src` asking the player to start at once (it was loaded by a click on play). */
export function withAutoplay(src) {
  const [base, hash] = String(src).split("#");
  return base + (base.includes("?") ? "&" : "?") + "autoplay=1" + (hash ? "#" + hash : "");
}

export default function mount(element, props) {
  const src = embedUrl(props && props.url, props && props.start);
  if (!src) return; // keep the fallback link
  const doc = element.ownerDocument;
  injectStyle(doc);
  const title = (props && props.title) || "Video";
  const box = doc.createElement("div");
  box.className = "helia-video";
  // Until played: the still and a play button (no third-party player yet).
  const play = doc.createElement("button");
  play.type = "button";
  play.className = "helia-video-play";
  play.setAttribute("aria-label", "Play: " + title);
  const yt = src.match(/youtube-nocookie\.com\/embed\/([A-Za-z0-9_-]+)/);
  if (yt) play.style.backgroundImage = "url(https://i.ytimg.com/vi/" + yt[1] + "/hqdefault.jpg)";
  play.addEventListener("click", () => {
    const f = doc.createElement("iframe");
    f.setAttribute("src", withAutoplay(src));
    f.setAttribute("title", title);
    f.setAttribute("allow", "accelerometer; autoplay; encrypted-media; fullscreen; picture-in-picture");
    f.setAttribute("allowfullscreen", "");
    f.setAttribute("referrerpolicy", "strict-origin-when-cross-origin");
    box.replaceChildren(f);
    f.focus();
  });
  box.appendChild(play);
  element.replaceChildren(box);
}
