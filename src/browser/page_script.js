// Plumivox page script (hand-written plain JavaScript, ES2020, no build step).
//
// Embedded with include_str! and run through Runtime.callFunctionOn with `this` = document.
// The single argument is an options object passed by CDP "arguments" (never spliced into this text):
//   { limit, nameMax, valueMax, scrollPostButton, scrollMargin }
// It only COLLECTS candidate elements and returns plain JSON. It never clicks, types or navigates,
// and it never reads password values. The one page change it can make is scrolling the composer's post
// button into view, and only when `scrollPostButton` is true (post_tweet's own checks). Selection, masking and decisions are made on the Rust side.
//
// Collected: visible elements of the top frame that intersect the viewport and have a role or a
// data-testid. Not collected: input[type=hidden], iframes and their content, zero-size or
// off-screen elements, elements with visibility:hidden. One exception: with `scrollPostButton`, the composer's
// text box (tweetTextarea_*) is kept even when wholly off-screen, so its text can be compared (hit is false).
// Each candidate also carries `hitTarget`: the nearest operable element at its centre point (what a
// click there would really reach), and `containsArticle`. Probe mode ({ probe: { x, y } }) returns
// only { v: 1, hitTarget } for one point.
function (opts) {
  "use strict";

  var o = opts || {};
  var limit = num(o.limit, 1, 1500, 700);
  var nameMax = num(o.nameMax, 20, 4000, 1000);
  var valueMax = num(o.valueMax, 20, 100000, 600);
  // Room kept between the post button and the window edge when it is scrolled (see placePostButton)
  var MARGIN = num(o.scrollMargin, 0, 400, 160);

  // A dialog, whether it is the native element or only marked by ARIA.
  var DIALOG = 'dialog,[role="dialog"],[role="alertdialog"],[aria-modal="true"]';
  var SELECTOR =
    "a[href], button, input, textarea, select, [role], [data-testid], [contenteditable], h1, h2, h3, article, dialog, " +
    '[data-composer] img[src^="blob:"], [data-composer] video, [data-testid="attachments"] video';
  var NAME_FROM_CONTENT = {
    button: 1, link: 1, heading: 1, tab: 1, menuitem: 1, option: 1, checkbox: 1, radio: 1,
    switch: 1, alert: 1, status: 1, dialog: 1, alertdialog: 1, tooltip: 1,
    menuitemradio: 1, menuitemcheckbox: 1
  };
  var IMPLICIT_ROLE = {
    button: "button", textarea: "textbox", dialog: "dialog", nav: "navigation", main: "main",
    header: "banner", footer: "contentinfo", aside: "complementary", form: "form", ul: "list",
    ol: "list", li: "listitem", article: "article", img: "img", option: "option",
    h1: "heading", h2: "heading", h3: "heading", h4: "heading", h5: "heading", h6: "heading"
  };
  var INPUT_ROLE = {
    button: "button", submit: "button", reset: "button", image: "button", checkbox: "checkbox",
    radio: "radio", range: "slider", number: "spinbutton", file: "file-input", search: "searchbox"
  };
  // What a real click on the page would reach: the nearest operable ancestor of the element under the point.
  var OPERABLE =
    "button, a[href], input, textarea, select, summary, iframe, frame, object, embed, article, " +
    "[contenteditable], [data-testid], [role~=button], [role~=link], [role~=menuitem], " +
    "[role~=menuitemcheckbox], [role~=menuitemradio], [role~=tab], [role~=checkbox], [role~=switch], " +
    "[role~=option], [role~=radio], [role~=textbox], [role~=searchbox], [role~=combobox], [role~=slider]";
  var NO_VALUE_TYPES = {
    password: 1, checkbox: 1, radio: 1, button: 1, submit: 1, reset: 1, image: 1, file: 1
  };

  var width = window.innerWidth || document.documentElement.clientWidth || 0;
  var height = window.innerHeight || document.documentElement.clientHeight || 0;
  var authors = new Map();
  var hitCache = new Map();

  // X serves some accounts a screen without data-testid. The few controls the fixed steps need are recognised there by
  // structure and reported under the test id they have on the other screen, so every rule on the Rust side applies as is.
  var knownIds = new Map();
  // Videos of the tagged composer that sit in no tile: each is the attachment itself
  var looseVideos = new Set();
  var untaggedComposers = [];
  recogniseUntaggedControls();

  // A video in the tagged composer may sit in no tile (role="group"); it is then reported as the attachment itself.
  var videos = document.querySelectorAll('[data-testid="attachments"] video');
  for (var v = 0; v < videos.length; v++) {
    if (!inAttachmentTile(videos[v])) looseVideos.add(videos[v]);
  }

  // Probe mode: only re-read what is on top at one point (used right before a click). Nothing else is collected.
  if (o.probe && typeof o.probe.x === "number" && typeof o.probe.y === "number") {
    return { v: 1, hitTarget: hitTargetAt(Math.round(o.probe.x), Math.round(o.probe.y)) };
  }

  var composerRoots = findComposerRoots();
  // Opt-in (post_tweet only, never from the generic actions): bring the composer's post button into the window
  // BEFORE collecting, so a tall composer (long text + image preview) does not push it out of the window.
  // This only scrolls; it never clicks. `postButtons` reports plain numbers (top/bottom after the scroll).
  var postButtons = o.scrollPostButton === true ? scrollPostButtonIntoView() : [];

  var candidates = [];
  var truncated = false;
  var nodes = document.querySelectorAll(SELECTOR);
  for (var i = 0; i < nodes.length; i++) {
    var c = describe(nodes[i], candidates.length);
    if (!c) continue;
    if (candidates.length >= limit) {
      truncated = true;
      break;
    }
    candidates.push(c);
  }

  return {
    v: 1,
    page: {
      host: location.host,
      path: location.pathname,
      width: width,
      height: height,
      ready: document.readyState
    },
    truncated: truncated,
    postButtons: postButtons,
    candidates: candidates
  };

  // ---- helpers (function declarations are hoisted) ----

  function num(v, lo, hi, d) {
    return typeof v === "number" && isFinite(v) ? Math.min(hi, Math.max(lo, Math.floor(v))) : d;
  }

  function oneLine(s) {
    return String(s == null ? "" : s).replace(/\s+/g, " ").trim();
  }

  function clip(s, n) {
    return s.length > n ? s.slice(0, n) : s;
  }

  function lower(el, attr) {
    return (el.getAttribute(attr) || "").trim().toLowerCase();
  }

  function triState(v) {
    if (v === "true") return true;
    if (v === "false") return false;
    return null;
  }

  function testidOf(el) {
    // a loose video counts as the attachment even when it has a test id of its own
    if (looseVideos.has(el)) return "attachments";
    return el.getAttribute("data-testid") || knownIds.get(el) || "";
  }

  // Each part is used only when the page has no tagged counterpart. Ambiguity is never resolved here: a doubtful profile
  // link stays unknown, and doubtful composers are all reported, so the "exactly one" checks on the Rust side stop.
  function recogniseUntaggedControls() {
    if (!document.querySelector('[data-testid="AppTabBar_Profile_Link"]')) {
      var profile = untaggedProfileLink();
      if (profile) knownIds.set(profile, "AppTabBar_Profile_Link");
    }
    if (document.querySelector('[data-testid^="tweetTextarea_"]')) return;
    var composers = document.querySelectorAll("[data-composer]");
    for (var i = 0; i < composers.length; i++) {
      var root = composers[i];
      var areas = root.querySelectorAll("textarea");
      if (root.closest("article") || areas.length === 0) continue;
      var buttons = Array.from(root.querySelectorAll("button")).filter(isPostButton);
      if (buttons.length === 0) continue;
      for (var a = 0; a < areas.length; a++) knownIds.set(areas[a], "tweetTextarea_0");
      for (var b = 0; b < buttons.length; b++) knownIds.set(buttons[b], "tweetButtonInline");
      var previews = root.querySelectorAll('img[src^="blob:"], video');
      for (var p = 0; p < previews.length; p++) knownIds.set(previews[p], "attachments");
      untaggedComposers.push(root);
    }
  }

  // In the untagged composer the post button is the only one named by its text; the others are icons with aria-label.
  function isPostButton(button) {
    return !button.hasAttribute("aria-label") && !button.hasAttribute("aria-haspopup") && !!oneLine(button.textContent);
  }

  // The signed-in user's link in the main menu: the one navigation that links to home, explore and notifications, and
  // the one link in it whose path is a bare user name. Anything else (none, several) gives null.
  function untaggedProfileLink() {
    var menus = Array.from(document.querySelectorAll('nav, [role="navigation"]')).filter(function (nav) {
      return (
        !nav.closest('main, [role="main"], article') &&
        !nav.closest(DIALOG) &&
        !nav.querySelector("article") &&
        !!nav.querySelector('a[href="/home"]') &&
        !!nav.querySelector('a[href="/explore"]') &&
        !!nav.querySelector('a[href="/notifications"]')
      );
    });
    if (menus.length !== 1) return null;
    var links = Array.from(menus[0].querySelectorAll("a[href]")).filter(function (a) {
      var m = /^\/([A-Za-z0-9_]{1,15})\/?$/.exec(a.getAttribute("href"));
      return !!m && !/^(home|explore|notifications|messages|search|settings|compose|jobs|i)$/i.test(m[1]);
    });
    return links.length === 1 ? links[0] : null;
  }

  function postButtonsIn(root) {
    return Array.from(root.querySelectorAll("button, [data-testid]")).filter(function (el) {
      var id = testidOf(el);
      return id === "tweetButton" || id === "tweetButtonInline";
    });
  }

  // The post composer root = the nearest ancestor of a compose text area that also holds a post button.
  function findComposerRoots() {
    var roots = untaggedComposers.slice();
    var areas = document.querySelectorAll('[data-testid^="tweetTextarea_"]');
    for (var a = 0; a < areas.length; a++) {
      var node = areas[a].parentElement;
      while (node && node !== document.body) {
        if (node.querySelector('[data-testid="tweetButton"],[data-testid="tweetButtonInline"]')) {
          roots.push(node);
          break;
        }
        node = node.parentElement;
      }
    }
    return roots;
  }

  // The post buttons inside the composer roots (de-duplicated). Moves the page only when there is exactly one,
  // so an ambiguous screen is left alone (see placePostButton). Returns [{ top, bottom }] measured after the scroll.
  function scrollPostButtonIntoView() {
    var found = [];
    for (var r = 0; r < composerRoots.length; r++) {
      var list = postButtonsIn(composerRoots[r]);
      for (var b = 0; b < list.length; b++) {
        if (found.indexOf(list[b]) < 0) found.push(list[b]);
      }
    }
    if (found.length === 1) {
      try {
        placePostButton(found[0]);
      } catch (e) {
        // a scroll that cannot run only leaves the button where it was; the Rust side then reports why
      }
    }
    return found.map(function (button) {
      var rect = button.getBoundingClientRect();
      return { top: Math.round(rect.top), bottom: Math.round(rect.bottom) };
    });
  }

  // Minimal scroll that keeps the button off the window edge. A button flush with the bottom edge is covered
  // by what X pins there (bars, banners), and block:"center" pushes the text box out of the window, so:
  //  - bottom edge lower than (window height - margin): scroll so the bottom edge sits at that line;
  //  - button above the window: scroll so its top edge sits `margin` below the top;
  //  - otherwise (inside, with margin to spare): do not move.
  // Then, once only: if what covers the button's centre has a position:fixed/sticky ancestor lying below the
  // button's top, scroll further so the button's bottom edge is above that element's top edge.
  function placePostButton(button) {
    var line = Math.max(height - MARGIN, height / 2);
    var rect = button.getBoundingClientRect();
    if (rect.bottom > line) {
      scrollContentBy(button, rect.bottom - line);
    } else if (rect.top < 0) {
      scrollContentBy(button, rect.top - MARGIN);
    }
    var now = button.getBoundingClientRect();
    var cx = Math.round(now.left + now.width / 2);
    var cy = Math.round(now.top + now.height / 2);
    if (cx < 0 || cx >= width || cy < 0 || cy >= height) return;
    var over = document.elementFromPoint(cx, cy);
    if (!over || over === button || button.contains(over)) return;
    var pinned = pinnedAncestor(over);
    if (!pinned) return;
    var pinnedTop = pinned.getBoundingClientRect().top;
    if (pinnedTop > now.top && now.bottom > pinnedTop) {
      scrollContentBy(button, now.bottom - pinnedTop + 8);
    }
  }

  // The nearest position:fixed / position:sticky element at or above `el`, or null.
  function pinnedAncestor(el) {
    for (var node = el; node && node !== document.documentElement; node = node.parentElement) {
      var position = getComputedStyle(node).position;
      if (position === "fixed" || position === "sticky") return node;
    }
    return null;
  }

  // Scroll the page content by dy px (positive = content moves up): the nearest scrollable ancestor, else the window.
  function scrollContentBy(el, dy) {
    for (var node = el.parentElement; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {
      var overflowY = getComputedStyle(node).overflowY;
      if ((overflowY === "auto" || overflowY === "scroll") && node.scrollHeight > node.clientHeight) {
        node.scrollTo({ top: node.scrollTop + dy, behavior: "instant" });
        return;
      }
    }
    window.scrollTo({ top: (window.scrollY || 0) + dy, left: window.scrollX || 0, behavior: "instant" });
  }

  function inComposer(el) {
    for (var r = 0; r < composerRoots.length; r++) {
      if (composerRoots[r].contains(el)) return true;
    }
    return false;
  }

  // "@name" of the article's author, taken from the User-Name block's profile link. Screens without testids have
  // no such block: there it is the first profile link of this article (not of a nested one) with an ltr name whose
  // user also owns a status link of this article (a "reposted by" heading does not).
  function authorOf(article) {
    if (!article) return null;
    if (authors.has(article)) return authors.get(article);
    var link = article.querySelector('[data-testid="User-Name"] a[href^="/"]');
    var names = link ? [] : article.querySelectorAll('a[href^="/"] span[dir="ltr"]');
    for (var i = 0; i < names.length && !link; i++) {
      var own = names[i].closest("a");
      var user = own.getAttribute("href");
      if (own.closest("article") !== article || !/^\/[A-Za-z0-9_]{1,15}$/.test(user)) continue;
      var statuses = article.querySelectorAll('a[href^="' + user + '/status/"]');
      for (var s = 0; s < statuses.length && !link; s++) if (statuses[s].closest("article") === article) link = own;
    }
    var m = link ? /^\/([A-Za-z0-9_]{1,15})(?:[/?#]|$)/.exec(link.getAttribute("href") || "") : null;
    var author = m ? "@" + m[1] : null;
    authors.set(article, author);
    return author;
  }

  function roleOf(el) {
    var explicit = lower(el, "role").split(/\s+/)[0];
    if (explicit && explicit !== "presentation" && explicit !== "none" && explicit !== "generic") {
      return explicit;
    }
    var tag = el.tagName.toLowerCase();
    if (tag === "a") return el.hasAttribute("href") ? "link" : "";
    if (tag === "input") {
      var type = lower(el, "type") || "text";
      return INPUT_ROLE[type] || "textbox";
    }
    if (tag === "select") return el.multiple ? "listbox" : "combobox";
    var ce = el.getAttribute("contenteditable");
    if (ce !== null && ce.toLowerCase() !== "false") return "textbox";
    return IMPLICIT_ROLE[tag] || "";
  }

  function labelledBy(el) {
    var ids = el.getAttribute("aria-labelledby");
    if (!ids) return "";
    var parts = [];
    var list = ids.split(/\s+/);
    for (var k = 0; k < list.length; k++) {
      var ref = list[k] ? document.getElementById(list[k]) : null;
      var t = ref ? oneLine(ref.textContent) : "";
      if (t) parts.push(t);
    }
    return parts.join(" ");
  }

  // True when a post (article) is inside the element (an article itself is not "containing" one).
  function holdsArticle(el, tag, inArticle) {
    return tag !== "article" && !inArticle && !!el.querySelector("article");
  }

  // The nearest operable element at a point (see OPERABLE) as plain facts, or null when nothing is there.
  // `opaque` = the point is inside an iframe or a shadow host, so the real target cannot be read.
  function hitTargetAt(x, y) {
    var top = document.elementFromPoint(x, y);
    if (!top) return null;
    if (hitCache.has(top)) return hitCache.get(top);
    var topTag = top.tagName.toLowerCase();
    var opaque = topTag === "iframe" || topTag === "frame" || topTag === "object" || topTag === "embed" || !!top.shadowRoot;
    var el = top.closest(OPERABLE) || top;
    var tag = el.tagName.toLowerCase();
    var testid = testidOf(el);
    var role = roleOf(el);
    var inArticle = tag !== "article" && !!el.closest("article");
    var href = hrefParts(el);
    var found = {
      tag: tag,
      testid: testid,
      role: role,
      name: clip(nameOf(el, role, tag, testid, inArticle, holdsArticle(el, tag, inArticle)), nameMax),
      inArticle: inArticle,
      hrefHost: href.host,
      hrefPath: href.path,
      inDialog: !!el.closest(DIALOG),
      inSheet: !!el.closest('[data-testid="sheetDialog"]'),
      opaque: opaque
    };
    hitCache.set(top, found);
    return found;
  }

  // Inside an article only aria-label is used: the visible text is the post body and must not leave the page.
  // An element that holds an article (a timeline cell, a dialog showing a post) is treated the same way.
  function nameOf(el, role, tag, testid, inArticle, hasArticle) {
    var label = oneLine(el.getAttribute("aria-label"));
    if (hasArticle) return label;
    var contentFirst = role === "alert" || role === "status" || role === "dialog" || role === "alertdialog";
    if (label && !(contentFirst && !inArticle && !!oneLine(el.textContent))) return label;
    if (inArticle) return "";
    var by = labelledBy(el);
    if (by) return by;
    if (el.labels && el.labels.length > 0) {
      var texts = [];
      for (var k = 0; k < el.labels.length; k++) texts.push(oneLine(el.labels[k].textContent));
      var joined = oneLine(texts.join(" "));
      if (joined) return joined;
    }
    if (tag === "img") return oneLine(el.getAttribute("alt"));
    if (NAME_FROM_CONTENT[role] === 1) {
      var t = oneLine(el.textContent);
      if (t) return t;
    } else if (!role && testid) {
      var brief = oneLine(el.textContent);
      if (brief && brief.length <= 120) return brief;
    }
    return oneLine(el.getAttribute("aria-placeholder") || el.getAttribute("placeholder") || el.getAttribute("title"));
  }

  // The current value of a form control. Never read for password / checkbox / button-like inputs.
  function valueOf(el, tag, type, role) {
    if (tag === "input") {
      if (NO_VALUE_TYPES[type] === 1) return null;
      return String(el.value);
    }
    if (tag === "textarea") return String(el.value);
    if (tag === "select") {
      var picked = [];
      for (var k = 0; k < el.selectedOptions.length; k++) picked.push(oneLine(el.selectedOptions[k].textContent));
      return picked.join(", ");
    }
    if (role === "textbox" || role === "searchbox") {
      var ce = el.getAttribute("contenteditable");
      if (ce !== null && ce.toLowerCase() !== "false") {
        // Draft.js の編集欄は、1 段落（空行を含む）が 1 つの [data-block] になる。innerText は空の段落や
        // ブロックの境界で改行の数が揺れるため、ブロックの textContent を "\n" で繋いで正確な行数で読む
        var blocks = el.querySelectorAll("[data-block='true']");
        if (blocks.length > 0) {
          var lines = [];
          for (var b = 0; b < blocks.length; b++) lines.push(String(blocks[b].textContent || ""));
          return lines.join("\n");
        }
        return String(el.innerText || el.textContent || "");
      }
    }
    return null;
  }

  function hrefParts(el) {
    var out = { path: null, host: null };
    if (el.tagName !== "A" || !el.hasAttribute("href")) return out;
    try {
      var u = new URL(el.href, location.href);
      if (u.protocol === "http:" || u.protocol === "https:") {
        out.path = u.pathname;
        out.host = u.host === location.host ? null : u.host;
      } else {
        out.path = "";
        out.host = u.protocol;
      }
    } catch (e) {
      out.path = "";
      out.host = "invalid:";
    }
    return out;
  }

  function describe(el, index) {
    var tag = el.tagName.toLowerCase();
    var type = tag === "input" ? lower(el, "type") || "text" : "";
    if (type === "hidden") return null;
    var testid = testidOf(el);
    var role = roleOf(el);
    if (!role && !testid) return null;

    var rect = el.getBoundingClientRect();
    if (!(rect.width > 0 && rect.height > 0)) return null;
    var x0 = Math.max(0, rect.left);
    var y0 = Math.max(0, rect.top);
    var x1 = Math.min(width, rect.right);
    var y1 = Math.min(height, rect.bottom);
    if (!(x1 > x0 && y1 > y0)) {
      // post_tweet's own checks (scrollPostButton) bring the post button into the window. With long text and an
      // image preview the composer can then lie wholly outside the window, yet its text must still be compared
      // before the click. Keep only that text box, never as a click target (hit is false, center is off-window).
      if (!(o.scrollPostButton === true && /^tweetTextarea_/.test(testid) && inComposer(el))) return null;
      x0 = rect.left;
      y0 = rect.top;
      x1 = rect.right;
      y1 = rect.bottom;
    }
    var style = getComputedStyle(el);
    if (style.visibility === "hidden" || style.display === "none") return null;

    var article = tag === "article" ? el : el.closest("article");
    var inArticle = tag !== "article" && !!article;
    var cx = Math.round((x0 + x1) / 2);
    var cy = Math.round((y0 + y1) / 2);
    var top = document.elementFromPoint(cx, cy);
    var hit = !!top && (top === el || el.contains(top));
    var coveredBy = null;
    if (!hit && top) {
      coveredBy = { tag: top.tagName.toLowerCase(), testid: testidOf(top), role: roleOf(top) };
    }
    var hitTarget = hit ? hitTargetAt(cx, cy) : null;
    var hasArticle = holdsArticle(el, tag, inArticle);

    var rawValue = inArticle ? null : valueOf(el, tag, type, role);
    var href = hrefParts(el);
    var selected = tag === "option" ? !!el.selected : triState(el.getAttribute("aria-selected"));
    var checked = type === "checkbox" || type === "radio" ? !!el.checked : triState(el.getAttribute("aria-checked"));

    return {
      idx: index,
      tag: tag,
      testid: testid,
      role: role,
      name: clip(nameOf(el, role, tag, testid, inArticle, hasArticle), nameMax),
      value: rawValue === null ? null : clip(rawValue, valueMax),
      valueLength: rawValue === null ? 0 : Array.from(rawValue).length,
      inputType: type,
      hrefPath: href.path,
      hrefHost: href.host,
      disabled: !!el.disabled || el.getAttribute("aria-disabled") === "true",
      checked: checked,
      expanded: triState(el.getAttribute("aria-expanded")),
      selected: selected,
      focused: document.activeElement === el,
      visible: parseFloat(style.opacity) > 0,
      rect: { x: Math.round(rect.left), y: Math.round(rect.top), w: Math.round(rect.width), h: Math.round(rect.height) },
      center: { x: cx, y: cy },
      hit: hit,
      coveredBy: coveredBy,
      hitTarget: hitTarget,
      containsArticle: hasArticle,
      inArticle: inArticle,
      author: authorOf(article),
      inDialog: !!el.closest(DIALOG),
      inAlert: !!el.closest('[role="alert"]'),
      inSheet: !!el.closest('[data-testid="sheetDialog"]'),
      inComposer: inComposer(el),
      // one medium counts once: what lies inside a tile (a video player's own groups) is not an attachment of its own
      inAttachments:
        (knownIds.get(el) === "attachments" || !!el.closest('[data-testid="attachments"]')) &&
        !inAttachmentTile(el) &&
        !isControlGroup(el)
    };
  }

  // Next to a loose video, a group without any picture or video only holds controls, not a second medium.
  function isControlGroup(el) {
    return looseVideos.size > 0 && el.getAttribute("role") === "group" && !el.querySelector("img, video");
  }

  // Whether `el` has a tile (role="group") between itself and the attachments box.
  function inAttachmentTile(el) {
    if (!el.closest('[data-testid="attachments"]')) return false;
    for (var p = el.parentElement; p && p.getAttribute("data-testid") !== "attachments"; p = p.parentElement) {
      if (p.getAttribute("role") === "group") return true;
    }
    return false;
  }
}
