// base dos papéis interativos do WacOS: tela cheia, 60 quadros/s no máximo (a tela pode ter 174 Hz), mouse e clique
// (o WacOS repassa o mouse que passa pelo vazio da mesa para a página)
const W = { c: document.createElement('canvas'), mx: -1, my: -1, temMouse: false, cliques: [] };
document.body.appendChild(W.c);
W.g = W.c.getContext('2d');
function tamanho() { W.c.width = innerWidth * devicePixelRatio; W.c.height = innerHeight * devicePixelRatio; W.w = W.c.width; W.h = W.c.height; if (W.redim) W.redim(); }
addEventListener('resize', tamanho);
addEventListener('mousemove', e => { W.mx = e.clientX * devicePixelRatio; W.my = e.clientY * devicePixelRatio; W.temMouse = true; W.ultimoMouse = performance.now(); });
addEventListener('mousedown', e => W.cliques.push({ x: e.clientX * devicePixelRatio, y: e.clientY * devicePixelRatio, t: performance.now() }));
function rodar(quadro) {
  let antes = 0;
  function laco(t) {
    requestAnimationFrame(laco);
    if (t - antes < 1000 / 61) return;
    const dt = Math.min(0.05, (t - (antes || t)) / 1000);
    antes = t;
    // sem mouse há 4 s: o papel se mexe sozinho
    if (W.temMouse && t - W.ultimoMouse > 4000) W.temMouse = false;
    quadro(t / 1000, dt);
    W.cliques.length = 0;
  }
  tamanho();
  requestAnimationFrame(laco);
}
