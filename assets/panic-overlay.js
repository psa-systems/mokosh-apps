// Crash-overlay button wiring.
//
// The Rust wasm panic hook (src/platform/panic_hook.rs) writes the
// panic text to window.__mokosh_last_panic and removes `hidden` from
// `#panic-overlay` from inside the panicking callstack, before the
// WASM instance can be destroyed. This file only attaches the Reload
// and Copy handlers so both work without any WASM participation once
// the overlay is visible.
//
// Same-origin external file because the SPA's CSP directive
// `script-src 'self' 'wasm-unsafe-eval'` refuses inline execution
// without a nonce or hash. `defer` in index.html guarantees the
// overlay's DOM is parsed before this script runs.
(function () {
  function showOverlay() {
    var overlay = document.getElementById('panic-overlay');
    if (overlay) {
      overlay.removeAttribute('hidden');
    }
  }

  function readPanicText() {
    var p = window.__mokosh_last_panic;
    if (p && typeof p.text === 'string' && p.text.length > 0) {
      return p.text;
    }
    var el = document.getElementById('panic-overlay-text');
    return el ? (el.textContent || '') : '';
  }

  var reload = document.getElementById('panic-overlay-reload');
  if (reload) {
    reload.addEventListener('click', function () {
      window.location.reload();
    });
  }

  var copy = document.getElementById('panic-overlay-copy');
  var status = document.getElementById('panic-overlay-copy-status');
  if (copy) {
    copy.addEventListener('click', function () {
      var text = readPanicText();
      function markCopied() {
        if (status) {
          status.textContent = 'Copied';
          setTimeout(function () {
            status.textContent = '';
          }, 2000);
        }
      }
      function markFailed() {
        if (status) {
          status.textContent = 'Copy failed; select the details text manually';
        }
      }
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(markCopied, markFailed);
      } else {
        // Older browser or an insecure context. Fall back to a
        // detached textarea + execCommand so the Copy button still
        // yields something; a complete failure gets the status line.
        try {
          var ta = document.createElement('textarea');
          ta.value = text;
          ta.setAttribute('readonly', '');
          ta.style.position = 'fixed';
          ta.style.top = '-1000px';
          document.body.appendChild(ta);
          ta.select();
          var ok = document.execCommand('copy');
          document.body.removeChild(ta);
          if (ok) {
            markCopied();
          } else {
            markFailed();
          }
        } catch (_) {
          markFailed();
        }
      }
    });
  }

  // Belt and braces: if window.__mokosh_last_panic is already populated
  // by the time this defer script runs (a very-early boot panic can
  // write it before `DOMContentLoaded`), make sure the overlay is
  // visible. The Rust hook already removes `hidden`, so this is a
  // no-op in the usual case.
  if (window.__mokosh_last_panic) {
    showOverlay();
  }
})();
