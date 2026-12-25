// Runs inside the hidden Google Images window. Extracts the first image
// results and hands them to Meta through the document title.
(function () {
  if (!/(^|\.)google\.[a-z.]+$/.test(location.hostname) || location.pathname !== '/search') return;
  var q = new URLSearchParams(location.search).get('q') || '';
  var sent = false, tries = 0;

  function decode(s) {
    try { return JSON.parse('"' + s + '"'); } catch (e) { return s; }
  }

  // Google embeds results as [thumbnailUrl, h, w] followed by [originalUrl, h, w].
  function fromData() {
    var html = document.documentElement.innerHTML;
    var re = /\["(https?:\/\/(?:[^"\\]|\\.)*)",(\d+),(\d+)\]/g, m, items = [];
    while ((m = re.exec(html))) items.push({ u: decode(m[1]), h: +m[2], w: +m[3] });
    var out = [], seen = {};
    for (var i = 0; i < items.length - 1; i++) {
      var t = items[i], o = items[i + 1];
      if (/encrypted-tbn\d\.gstatic\.com/.test(t.u) && !/gstatic\.com/.test(o.u)) {
        if (!seen[o.u]) { seen[o.u] = 1; out.push({ thumb: t.u, full: o.u, w: o.w, h: o.h }); }
        i++;
      }
    }
    return out;
  }

  // Fallback: visible result thumbnails only.
  function fromImages() {
    var out = [], seen = {};
    var imgs = document.querySelectorAll('img');
    for (var i = 0; i < imgs.length; i++) {
      var img = imgs[i], s = img.currentSrc || img.src || '';
      var ok = /^https:\/\/encrypted-tbn\d\.gstatic\.com\/images/.test(s) ||
               (/^data:image\/(jpeg|png|webp)/.test(s) && s.length > 1500);
      if (ok && !seen[s] && (img.naturalWidth || img.width) >= 60) {
        seen[s] = 1;
        out.push({ thumb: s, full: '', w: img.naturalWidth, h: img.naturalHeight });
      }
    }
    return out;
  }

  function send(list) {
    if (sent) return;
    sent = true;
    document.title = 'META::' + JSON.stringify({ q: q, images: list.slice(0, 10) });
  }

  function tick() {
    tries++;
    var list = fromData();
    if (list.length < 10) {
      var alt = fromImages();
      if (alt.length > list.length) list = alt;
    }
    if (list.length >= 10 || (tries >= 16 && list.length) || tries >= 48) return send(list);
    setTimeout(tick, 250);
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', function () { setTimeout(tick, 150); });
  else setTimeout(tick, 150);
})();
