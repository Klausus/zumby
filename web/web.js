// El sistema de quien entra, los zumbidos y la galería. Sin esto la página se ve entera, como en Mac.
(() => {
  const raiz = document.documentElement;
  raiz.classList.add("js");

  // En un móvil o en un sistema que no se reconoce se ofrece la única versión que hay.
  const ua = navigator.userAgent;
  const movil = /Android|iPhone|iPad/.test(ua);
  const sistema = movil ? "mac" : /Windows/.test(ua) ? "windows" : /Linux|X11|CrOS/.test(ua) ? "linux" : "mac";
  raiz.dataset.sistema = sistema;

  addEventListener("DOMContentLoaded", () => {
    const todos = (selector) => [...document.querySelectorAll(selector)];

    const botones = todos("[data-poner]");
    const poner = (cual) => {
      raiz.dataset.sistema = cual;
      botones.forEach((b) => b.setAttribute("aria-pressed", b.dataset.poner === cual));
    };
    poner(sistema);
    botones.forEach((b) => b.addEventListener("click", () => poner(b.dataset.poner)));

    todos("[data-otras]").forEach((b) =>
      b.addEventListener("click", () => {
        const lista = document.getElementById(b.getAttribute("aria-controls"));
        lista.hidden = !lista.hidden;
        b.setAttribute("aria-expanded", !lista.hidden);
      }),
    );

    const fichas = todos("[data-vista]");
    fichas.forEach((f) =>
      f.addEventListener("click", () => {
        fichas.forEach((x) => {
          const puesta = x === f;
          x.setAttribute("aria-pressed", puesta);
          document.getElementById("vista-" + x.dataset.vista).classList.toggle("puesta", puesta);
        });
      }),
    );

    let zumbidos = 0;
    const ventanas = document.getElementById("ventanas");
    document.getElementById("zumbar")?.addEventListener("click", () => {
      zumbidos += 1;
      document.getElementById("aviso").textContent =
        zumbidos === 1 ? "Has enviado un zumbido." : `Has enviado ${zumbidos} zumbidos.`;
      // Leer el ancho entre medias hace que la animación empiece otra vez aunque no haya terminado.
      ventanas.classList.remove("temblando");
      void ventanas.offsetWidth;
      ventanas.classList.add("temblando");
    });
  });
})();
