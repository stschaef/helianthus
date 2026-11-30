var P=Object.defineProperty;var F=(i,e,t)=>e in i?P(i,e,{enumerable:!0,configurable:!0,writable:!0,value:t}):i[e]=t;var l=(i,e,t)=>F(i,typeof e!="symbol"?e+"":e,t);function n(i,e,...t){let s=document.createElement(i);if(e){for(let[r,a]of Object.entries(e))if(!(a==null||a===!1))if(r==="on")for(let[o,d]of Object.entries(a))s.addEventListener(o,d);else r==="class"?s.className=String(a):r==="html"?s.innerHTML=String(a):r in s&&typeof a!="string"?s[r]=a:s.setAttribute(r,a===!0?"":String(a))}return N(s,t),s}function N(i,e){for(let t of e)t==null||t===!1||(Array.isArray(t)?N(i,t):typeof t=="string"||typeof t=="number"?i.appendChild(document.createTextNode(String(t))):i.appendChild(t))}function L(i,e,t){if(typeof document>"u")return;if(!document.getElementById(i)){let r=document.createElement("style");r.id=i,r.textContent=e,document.head.appendChild(r)}let s=t&&typeof t.getRootNode=="function"?t.getRootNode():null;if(s&&s!==document&&s.host&&!s.querySelector(`style[data-helia-style="${i}"]`)){let r=document.createElement("style");r.setAttribute("data-helia-style",i),r.textContent=e,s.appendChild(r)}}var u=i=>i.replace(/[&<>"']/g,e=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[e]);function R(i,e){let t,s=(...r)=>{t&&clearTimeout(t),t=setTimeout(()=>i(...r),e)};return s.cancel=()=>t&&clearTimeout(t),s}var $={get(i){try{return globalThis.localStorage?.getItem(i)??null}catch{return null}},set(i,e){try{globalThis.localStorage?.setItem(i,e)}catch{}},del(i){try{globalThis.localStorage?.removeItem(i)}catch{}}},_=`
.fxd { --fxd-accent: var(--helia-accent, #1f5f8b); --fxd-border: var(--helia-border, #d8d8d8);
  --fxd-muted: var(--helia-muted, #666); --fxd-bg: var(--helia-bg, #fff); --fxd-fg: var(--helia-fg, #1d1d1d);
  --fxd-code: var(--helia-code-bg, #f5f5f5); --fxd-err: var(--helia-error-fg, #b00020); --fxd-errbg: var(--helia-error-bg, #fdecee);
  --fxd-ok: #2e7d32; --fxd-okbg: color-mix(in srgb, #2e7d32 12%, transparent);
  --fxd-hl: color-mix(in srgb, var(--fxd-accent) 18%, transparent);
  --fxd-mark: var(--helia-mark, #fff3a0);
  --fxd-mono: var(--helia-font-mono, ui-monospace, SFMono-Regular, Menlo, Consolas, monospace);
  --fxd-radius: var(--helia-radius, 6px);
  font-size: 0.95em; color: var(--fxd-fg); margin: 1.2em 0; }
.fxd *, .fxd *::before, .fxd *::after { box-sizing: border-box; }
.fxd-panel { border: 1px solid var(--fxd-border); border-radius: var(--fxd-radius); background: var(--fxd-bg); }
.fxd-bar { display: flex; flex-wrap: wrap; gap: 0.4em; align-items: center; padding: 0.4em 0.5em;
  border-bottom: 1px solid var(--fxd-border); }
.fxd-bar:last-child { border-bottom: 0; }
.fxd button, .fxd select { font: inherit; font-size: 0.88em; padding: 0.25em 0.75em; border-radius: 999px;
  border: 1px solid var(--fxd-border); background: var(--fxd-bg); color: var(--fxd-fg); cursor: pointer; }
.fxd button:hover:not(:disabled) { border-color: var(--fxd-accent); }
.fxd button:focus-visible, .fxd select:focus-visible, .fxd textarea:focus-visible, .fxd input:focus-visible {
  outline: 2px solid var(--fxd-accent); outline-offset: 1px; }
.fxd button.fxd-primary { background: var(--fxd-accent); border-color: var(--fxd-accent); color: var(--fxd-bg); font-weight: 600; }
.fxd button:disabled { opacity: 0.45; cursor: default; }
.fxd button[aria-pressed="true"] { background: var(--fxd-hl); border-color: var(--fxd-accent); }
.fxd-label { font-size: 0.78em; text-transform: uppercase; letter-spacing: 0.06em; color: var(--fxd-muted); font-weight: 600; }
.fxd-mono { font-family: var(--fxd-mono); }
.fxd-err { color: var(--fxd-err); }
.fxd-errbox { background: var(--fxd-errbg); color: var(--fxd-err); border-radius: var(--fxd-radius); padding: 0.5em 0.75em; }
.fxd-okbox { background: var(--fxd-okbg); color: var(--fxd-ok); border-radius: var(--fxd-radius); padding: 0.5em 0.75em; }
.fxd-spacer { flex: 1; }
.fxd-input { font-family: var(--fxd-mono); font-size: 0.95em; width: 100%; padding: 0.5em 0.6em; border: 1px solid var(--fxd-border);
  border-radius: var(--fxd-radius); background: var(--fxd-bg); color: var(--fxd-fg); }
.fxd-help { color: var(--fxd-muted); font-size: 0.88em; }
.fxd-kbd { font-family: var(--fxd-mono); font-size: 0.85em; border: 1px solid var(--fxd-border); border-bottom-width: 2px;
  border-radius: 4px; padding: 0 0.3em; }
@media (prefers-reduced-motion: reduce) { .fxd * { transition: none !important; animation: none !important; } }
`;function y(i,...e){i.replaceChildren(...e.filter(t=>t!=null&&t!==!1))}var H={alpha:"α",beta:"β",gamma:"γ",delta:"δ",epsilon:"ε",zeta:"ζ",eta:"η",theta:"θ",iota:"ι",kappa:"κ",lambda:"λ",mu:"μ",nu:"ν",xi:"ξ",omicron:"ο",pi:"π",rho:"ρ",sigma:"σ",tau:"τ",upsilon:"υ",phi:"φ",chi:"χ",psi:"ψ",omega:"ω",Alpha:"Α",Beta:"Β",Gamma:"Γ",Delta:"Δ",Theta:"Θ",Lambda:"Λ",Xi:"Ξ",Pi:"Π",Sigma:"Σ",Phi:"Φ",Psi:"Ψ",Omega:"Ω",sum:"∑",product:"∏",integral:"∫",infinity:"∞",oo:"∞",partial:"∂",nabla:"∇",in:"∈","in.not":"∉",subset:"⊂","subset.eq":"⊆",supset:"⊃",union:"∪",sect:"∩",emptyset:"∅",forall:"∀",exists:"∃",not:"¬",and:"∧",or:"∨",times:"×",div:"÷",dot:"⋅","dot.c":"⋅",dots:"…","dots.c":"⋯","dots.h":"…","dots.v":"⋮",cdot:"⋅",approx:"≈",equiv:"≡",prop:"∝",tilde:"∼",plus:"+",minus:"−","plus.minus":"±",arrow:"→","arrow.r":"→","arrow.l":"←","arrow.double":"⇒","arrow.r.double":"⇒",implies:"⟹",iff:"⟺","arrow.l.r":"↔",mapsto:"↦","arrow.t":"↑","arrow.b":"↓",compose:"∘",star:"⋆",top:"⊤",bot:"⊥",tack:"⊢","tack.r":"⊢",models:"⊨",ell:"ℓ",aleph:"ℵ",degree:"°",NN:"ℕ",ZZ:"ℤ",QQ:"ℚ",RR:"ℝ",CC:"ℂ",PP:"ℙ",space:" ",quad:" ",wide:"  ",thin:" ",lt:"<",gt:">",eq:"=",colon:":",angle:"∠",circle:"○",square:"□",diamond:"◇","angle.l":"⟨","angle.r":"⟩",floor:"⌊",ceil:"⌈"},X=[["<==>","⟺"],["==>","⟹"],["|->","↦"],["<=>","⇔"],["->","→"],["<-","←"],["=>","⇒"],["<=","≤"],[">=","≥"],["!=","≠"],[":=","≔"],["...","…"],["||","‖"],["*","∗"],["-","−"]],K=new Set(["in","in.not","subset","subset.eq","supset","union","sect","and","or","times","div","dot","dot.c","cdot","approx","equiv","prop","plus","minus","plus.minus","arrow","arrow.r","arrow.l","arrow.double","arrow.r.double","implies","iff","arrow.l.r","mapsto","compose","tack","tack.r","models","eq","lt","gt","colon"]),U=new Set(["sin","cos","tan","log","ln","exp","lim","max","min","sup","inf","det","dim","gcd","mod","arg","deg","ker","hom"]),C=class{constructor(e){this.s=e;l(this,"i",0)}peek(){return this.s[this.i]}eof(){return this.i>=this.s.length}ws(){for(;!this.eof()&&/\s/.test(this.peek());)this.i++}seq(e){let t=[];for(;!this.eof();){if(/\s/.test(this.peek())){let r=this.i;if(this.ws(),this.eof()||e.includes(this.peek()))break;t.push({t:"text",v:this.i-r>0?" ":""});continue}if(e.includes(this.peek()))break;let s=this.scripted();if(this.ws(),this.peek()==="/"){this.i++,this.ws();let r=this.scripted();s={t:"frac",num:T(s),den:T(r)}}t.push(s)}return{t:"seq",items:t}}scripted(){let e=this.atom(),t,s;for(;;)if(this.peek()==="_"&&!t)this.i++,t=T(this.atom());else if(this.peek()==="^"&&!s)this.i++,s=T(this.atom());else break;return t||s?{t:"script",base:e,sub:t,sup:s}:e}atom(){let e=this.peek();if(e===void 0)return{t:"text",v:""};if(e==="("||e==="["||e==="{"){let t=e==="("?")":e==="["?"]":"}";this.i++;let s=this.seq([t]);return this.peek()===t&&this.i++,{t:"group",body:s,open:e,close:t}}if(e==='"'){let t=this.i+1,s="";for(;t<this.s.length&&this.s[t]!=='"';)this.s[t]==="\\"&&t+1<this.s.length&&t++,s+=this.s[t++];return this.i=t+1,{t:"text",v:s,upright:!0}}if(e==="\\")return this.i+=2,{t:"text",v:this.s[this.i-1]??"",upright:!0};for(let[t,s]of X)if(this.s.startsWith(t,this.i))return this.i+=t.length,{t:"text",v:` ${s} `.replace(/^ ([∗−]) $/,"$1"),upright:!0};if(/[A-Za-z]/.test(e)){let t=this.i;for(;t<this.s.length&&/[A-Za-z.]/.test(this.s[t]);)t++;let s=this.s.slice(this.i,t);for(;s.endsWith(".");)s=s.slice(0,-1);if(this.i+=s.length,s.length===1)return{t:"text",v:s};if(s in H)return{t:"text",v:K.has(s)?` ${H[s]} `:H[s],upright:!0};if(s==="sqrt"&&this.peek()==="("){this.i++;let r=this.seq([")"]);return this.peek()===")"&&this.i++,{t:"root",body:r}}if(s==="frac"&&this.peek()==="("){this.i++;let r=this.seq([",",")"]);this.peek()===","&&this.i++;let a=this.seq([")"]);return this.peek()===")"&&this.i++,{t:"frac",num:r,den:a}}if((s==="op"||s==="upright"||s==="bold"||s==="cal"||s==="bb"||s==="italic")&&this.peek()==="("){this.i++;let r=this.seq([")"]);return this.peek()===")"&&this.i++,{t:"group",body:r,open:"",close:""}}return U.has(s)?{t:"text",v:s,upright:!0}:this.peek()==="("?{t:"text",v:s,upright:!0}:{t:"text",v:s,upright:!0}}if(/[0-9]/.test(e)){let t=this.i;for(;t<this.s.length&&/[0-9.]/.test(this.s[t]);)t++;let s=this.s.slice(this.i,t);return this.i=t,{t:"text",v:s,upright:!0}}return this.i++,"=<>+".includes(e)?{t:"text",v:` ${e} `,upright:!0}:e===","?{t:"text",v:", ",upright:!0}:e==="&"?{t:"text",v:" ",upright:!0}:{t:"text",v:e,upright:!0}}};function T(i){return i.t==="group"&&i.open==="("?i.body:i}function b(i){switch(i.t){case"text":return i.upright||i.v.length!==1||!/[A-Za-z]/.test(i.v)?u(i.v):`<i>${u(i.v)}</i>`;case"seq":return i.items.map(b).join("");case"group":return u(i.open)+b(i.body)+u(i.close);case"frac":return`<span class="fxm-frac"><span class="fxm-num">${b(i.num)}</span><span class="fxm-den">${b(i.den)}</span></span>`;case"root":return`<span class="fxm-root">√<span class="fxm-radicand">${b(i.body)}</span></span>`;case"script":return i.base.t==="text"&&["∑","∏","∫"].includes(i.base.v)&&(i.sub||i.sup)?`<span class="fxm-limits"><span class="fxm-sup">${i.sup?b(i.sup):""}</span><span class="fxm-big">${b(i.base)}</span><span class="fxm-sub">${i.sub?b(i.sub):""}</span></span>`:b(i.base)+(i.sub?`<sub>${b(i.sub)}</sub>`:"")+(i.sup?`<sup>${b(i.sup)}</sup>`:"")}}function I(i){try{let e=new C(i.trim());return b(e.seq([])).replace(/ {2,}/g," ").trim()}catch{return u(i)}}var B=`
.fxm { font-family: "STIX Two Math", "Cambria Math", "Latin Modern Math", "Times New Roman", serif; font-size: 1.08em; }
.fxm-display { display: block; text-align: center; margin: 0.8em 0; font-size: 1.15em; }
.fxm i { font-style: italic; }
.fxm-frac { display: inline-flex; flex-direction: column; vertical-align: middle; text-align: center; font-size: 0.9em; margin: 0 0.1em; }
.fxm-num { border-bottom: 1px solid currentColor; padding: 0 0.15em; }
.fxm-den { padding: 0 0.15em; }
.fxm-root .fxm-radicand { border-top: 1px solid currentColor; padding: 0 0.1em; }
.fxm-limits { display: inline-flex; flex-direction: column; vertical-align: middle; text-align: center; line-height: 1; }
.fxm-limits .fxm-big { font-size: 1.5em; }
.fxm-limits .fxm-sub, .fxm-limits .fxm-sup { font-size: 0.7em; }
`;var W=new TextEncoder,O=new TextDecoder;async function G(i){if(i instanceof WebAssembly.Module)return i;if(i instanceof ArrayBuffer||ArrayBuffer.isView(i))return WebAssembly.compile(i);let e=await fetch(String(i));if(!e.ok)throw new Error(`fetching ${i}: ${e.status}`);return WebAssembly.compile(await e.arrayBuffer())}async function D(i){let e=await G(i),t=(await WebAssembly.instantiate(e,{})).exports,s=(c,f)=>{let p=W.encode(f),g=t.helia_alloc(p.length);new Uint8Array(t.memory.buffer,g,p.length).set(p);let v=c(g,p.length),h=t.helia_result_len();return O.decode(new Uint8Array(t.memory.buffer,v,h))},r=()=>{try{let c=t.helia_panic_len();return O.decode(new Uint8Array(t.memory.buffer,t.helia_panic_ptr(),c))}catch{return""}},a=async()=>{t=(await WebAssembly.instantiate(e,{})).exports},o=()=>{t=new WebAssembly.Instance(e,{}).exports},d={lastMs:0,compile(c){let f=typeof performance<"u"?performance.now():Date.now(),p;try{p=JSON.parse(s((g,v)=>t.helia_compile(g,v),JSON.stringify(c)))}catch(g){let v=r()||String(g);o(),p={pages:{},titles:{},kinds:{},widgets:{},facts:[],diagnostics:[{entry:null,code:"E-RUNTIME",severity:"error",message:`internal error in the compiler (this is a bug): ${v}`,notes:[],start:null,end:null,line:null,col:null,end_line:null,end_col:null,from:null,to:null}]}}return d.lastMs=(typeof performance<"u"?performance.now():Date.now())-f,p},highlight(c){try{return s((f,p)=>t.helia_highlight(f,p),c)}catch{return o(),c.replace(/[&<>]/g,f=>f==="&"?"&amp;":f==="<"?"&lt;":"&gt;")}},version(){let c=t.helia_version();return O.decode(new Uint8Array(t.memory.buffer,c,t.helia_result_len()))}};return d}var A=class{constructor(e){this.opts=e;l(this,"root");l(this,"ta");l(this,"hl");l(this,"sq");l(this,"gutter");l(this,"layers");l(this,"tip");l(this,"status");l(this,"diags",[]);l(this,"escaped",!1);l(this,"lineH",20);l(this,"charW",8);this.ta=n("textarea",{class:"fxpg-ta",spellcheck:"false",autocapitalize:"off",autocomplete:"off",wrap:"off","aria-label":e.label,"aria-describedby":""}),this.ta.value=e.value,this.hl=n("pre",{class:"fxpg-hl","aria-hidden":"true"}),this.sq=n("pre",{class:"fxpg-sq","aria-hidden":"true"}),this.gutter=n("div",{class:"fxpg-gutter","aria-hidden":"true"}),this.layers=n("div",{class:"fxpg-layers"},this.hl,this.sq,this.ta),this.tip=n("div",{class:"fxpg-tip",role:"tooltip",hidden:!0}),this.status=n("div",{class:"fxpg-caret","aria-live":"polite"}),this.root=n("div",{class:"fxpg-editor"},n("div",{class:"fxpg-code"},n("div",{class:"fxpg-gutter-wrap"},this.gutter),this.layers,this.tip),this.status),this.ta.addEventListener("input",()=>{this.refresh(),this.opts.onChange(this.ta.value)}),this.ta.addEventListener("scroll",()=>this.sync()),this.ta.addEventListener("keydown",t=>this.key(t)),this.ta.addEventListener("keyup",()=>this.caretInfo()),this.ta.addEventListener("click",()=>this.caretInfo()),this.ta.addEventListener("mousemove",t=>this.hover(t)),this.ta.addEventListener("mouseleave",()=>this.tip.hidden=!0),this.refresh()}get value(){return this.ta.value}set value(e){this.ta.value=e,this.ta.scrollTop=0,this.ta.scrollLeft=0,this.refresh()}measure(){let e=n("span",{class:"fxpg-probe"},"x".repeat(100));this.layers.appendChild(e);let t=e.getBoundingClientRect();t.width>0&&(this.charW=t.width/100),t.height>0&&(this.lineH=t.height),e.remove()}focus(){this.ta.focus()}setDiagnostics(e){this.diags=e,this.paintSquiggles(),this.paintGutter(),this.caretInfo()}reveal(e){this.ta.focus(),this.ta.setSelectionRange(e,e);let s=(this.ta.value.slice(0,e).split(`
`).length-1)*this.lineH;(s<this.ta.scrollTop||s>this.ta.scrollTop+this.ta.clientHeight-2*this.lineH)&&(this.ta.scrollTop=Math.max(0,s-this.ta.clientHeight/3)),this.caretInfo()}refresh(){let e=this.ta.value,t;try{t=this.opts.highlight(e)}catch{t=u(e)}this.hl.innerHTML=t+`

`,this.paintSquiggles(),this.paintGutter(),this.sync()}paintSquiggles(){let e=this.ta.value,t=this.diags.map(a=>{let o=Math.max(0,Math.min(a.from,e.length)),d=Math.max(o,Math.min(a.to,e.length));return d===o&&(o<e.length&&e[o]!==`
`?d=o+1:o>0&&(o-=1)),{from:o,to:d,d:a}}).sort((a,o)=>a.from-o.from),s="",r=0;for(let a of t)a.from<r||(s+=u(e.slice(r,a.from)),s+=`<span class="fxpg-sq-${a.d.severity}">${u(e.slice(a.from,a.to))}</span>`,r=a.to);s+=u(e.slice(r)),this.sq.innerHTML=s+`

`}paintGutter(){let e=this.ta.value.split(`
`).length,t=new Map;for(let r of this.diags)(!t.has(r.line)||r.severity==="error")&&t.set(r.line,r);let s=[];for(let r=1;r<=e;r++){let a=t.get(r);s.push(a?`<div class="fxpg-ln fxpg-ln-${a.severity}" title="${u(a.message)}">${r}</div>`:`<div class="fxpg-ln">${r}</div>`)}this.gutter.innerHTML=s.join("")+'<div class="fxpg-ln">&nbsp;</div>'}sync(){let e=`translate(${-this.ta.scrollLeft}px, ${-this.ta.scrollTop}px)`;this.hl.style.transform=e,this.sq.style.transform=e,this.gutter.style.transform=`translateY(${-this.ta.scrollTop}px)`}offsetAt(e){let t=this.ta.getBoundingClientRect(),s=getComputedStyle(this.ta),r=e.clientX-t.left-parseFloat(s.paddingLeft)+this.ta.scrollLeft,a=e.clientY-t.top-parseFloat(s.paddingTop)+this.ta.scrollTop;if(r<0||a<0)return null;let o=Math.floor(a/this.lineH),d=Math.floor(r/this.charW),c=this.ta.value.split(`
`);if(o>=c.length||d>c[o].length)return null;let f=0;for(let p=0;p<o;p++)f+=c[p].length+1;return f+d}diagAt(e){return this.diags.find(t=>e>=t.from&&e<=Math.max(t.to,t.from+1)-(t.to>t.from?1:0))}hover(e){let t=this.offsetAt(e),s=t===null?void 0:this.diagAt(t);if(!s){this.tip.hidden=!0;return}this.tip.innerHTML=`<span class="fxpg-tip-code">${u(s.code)}</span> ${u(s.message)}`,this.tip.className=`fxpg-tip fxpg-tip-${s.severity}`;let r=this.root.getBoundingClientRect();this.tip.style.left=`${Math.min(e.clientX-r.left+12,r.width-260)}px`,this.tip.style.top=`${e.clientY-r.top+18}px`,this.tip.hidden=!1}caretInfo(){let e=this.ta.selectionStart,t=this.ta.value.slice(0,e),s=t.split(`
`).length,r=e-t.lastIndexOf(`
`),a=this.diagAt(e);this.status.innerHTML=`<span class="fxpg-pos">Ln ${s}, Col ${r}</span>`+(a?` <span class="fxpg-caret-${a.severity}">${u(a.code)}: ${u(a.message)}</span>`:"")}insert(e,t=this.ta.selectionStart,s=this.ta.selectionEnd){this.ta.setSelectionRange(t,s),typeof document.execCommand=="function"&&document.execCommand("insertText",!1,e)||(this.ta.setRangeText(e,t,s,"end"),this.ta.dispatchEvent(new Event("input")))}key(e){let t=this.ta,s=e.ctrlKey||e.metaKey;if(e.key==="Escape"){this.escaped=!0;return}if(e.key==="Tab"&&!this.escaped&&!s){e.preventDefault();let r=t.value,a=t.selectionStart,o=t.selectionEnd,d=r.lastIndexOf(`
`,a-1)+1;if(a===o&&!e.shiftKey){this.insert("  ");return}let c=r.indexOf(`
`,o-(o>a&&r[o-1]===`
`?1:0)),f=c<0?r.length:c,p=r.slice(d,f),g=e.shiftKey?p.replace(/^ {1,2}/gm,""):p.replace(/^/gm,"  ");this.insert(g,d,f),t.setSelectionRange(d,d+g.length);return}if(this.escaped=!1,e.key==="Enter"&&s){e.preventDefault(),this.opts.onRun();return}if((e.key==="s"||e.key==="S")&&s){e.preventDefault(),this.opts.onRun();return}if(e.key==="Enter"&&!e.shiftKey&&!e.altKey){let r=t.value,a=t.selectionStart,o=r.lastIndexOf(`
`,a-1)+1,d=r.slice(o,a).match(/^[ \t]*/)[0],c=/[\[({]\s*$/.test(r.slice(o,a));(d||c)&&(e.preventDefault(),this.insert(`
`+d+(c?"  ":"")));return}if(e.key==="/"&&s){e.preventDefault();let r=t.value,a=t.selectionStart,o=t.selectionEnd,d=r.lastIndexOf(`
`,a-1)+1,c=r.indexOf(`
`,o),f=c<0?r.length:c,g=r.slice(d,f).split(`
`),v=g.every(x=>/^\s*\/\//.test(x)||!x.trim()),h=g.map(x=>v?x.replace(/^(\s*)\/\/ ?/,"$1"):x.trim()?"// "+x:x).join(`
`);this.insert(h,d,f),t.setSelectionRange(d,d+h.length)}}},z=`
.fxpg-editor { display: flex; flex-direction: column; min-height: 0; flex: 1; }
.fxpg-code { position: relative; display: flex; flex: 1; min-height: 16em; overflow: hidden;
  background: var(--fxd-code); border-radius: 0 0 0 var(--fxd-radius); }
.fxpg-gutter-wrap { flex: none; width: 3.2em; overflow: hidden; border-right: 1px solid var(--fxd-border);
  background: color-mix(in srgb, var(--fxd-code) 70%, var(--fxd-bg)); }
.fxpg-gutter { padding: 10px 0; }
.fxpg-ln { font: 13px/20px var(--fxd-mono); text-align: right; padding-right: 0.6em; color: var(--fxd-muted); opacity: 0.8;
  font-variant-numeric: tabular-nums; }
.fxpg-ln-error { color: var(--fxd-err); opacity: 1; font-weight: 700; box-shadow: inset 3px 0 0 var(--fxd-err); }
.fxpg-ln-warning { color: #b26a00; opacity: 1; box-shadow: inset 3px 0 0 #e0a100; }
.fxpg-layers { position: relative; flex: 1; min-width: 0; overflow: hidden; }
.fxpg-hl, .fxpg-sq, .fxpg-ta, .fxpg-probe { font: 13px/20px var(--fxd-mono); tab-size: 2; letter-spacing: 0;
  font-variant-ligatures: none; white-space: pre; }
.fxpg-hl, .fxpg-sq { position: absolute; inset: 0 auto auto 0; margin: 0; padding: 10px 12px; pointer-events: none;
  background: none; border: 0; min-width: 100%; }
.fxpg-sq { color: transparent; }
.fxpg-sq-error { text-decoration: underline wavy var(--fxd-err); text-decoration-skip-ink: none;
  text-underline-offset: 3px; background: color-mix(in srgb, var(--fxd-err) 10%, transparent); }
.fxpg-sq-warning { text-decoration: underline wavy #e0a100; text-decoration-skip-ink: none; text-underline-offset: 3px; }
.fxpg-sq-info { text-decoration: underline dotted var(--fxd-muted); }
.fxpg-ta { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; padding: 10px 12px; border: 0;
  resize: none; background: transparent; color: transparent; caret-color: var(--fxd-fg); overflow: auto; outline: none; }
.fxpg-ta::selection { background: color-mix(in srgb, var(--fxd-accent) 30%, transparent); color: transparent; }
.fxpg-ta:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--fxd-accent); }
.fxpg-probe { position: absolute; visibility: hidden; }
.fxpg-hl .hl-source { color: var(--fxd-fg); }
.fxpg-tip { position: absolute; z-index: 5; max-width: 28em; padding: 0.4em 0.6em; border-radius: var(--fxd-radius);
  background: var(--fxd-fg); color: var(--fxd-bg); font-size: 0.85em; box-shadow: 0 4px 16px rgb(0 0 0 / 0.2); pointer-events: none; }
.fxpg-tip-code { font-family: var(--fxd-mono); font-weight: 700; }
.fxpg-caret { font-size: 0.8em; padding: 0.25em 0.6em; border-top: 1px solid var(--fxd-border); color: var(--fxd-muted);
  min-height: 1.9em; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.fxpg-caret-error { color: var(--fxd-err); font-weight: 600; }
.fxpg-caret-warning { color: #b26a00; }
.fxpg-pos { font-variant-numeric: tabular-nums; }
`;var m=(i,e,...t)=>i.facts.filter(s=>s.relation===e&&t.every((r,a)=>r===void 0||s.args[a]===r)),w=(i,e)=>i.pages[e]??"",S={label:"No errors",test:(i,e)=>!i.error&&!i.diagnostics.some(t=>t.severity==="error"&&(t.entry===null||t.entry in e))},Y=/\b(alpha|beta|gamma|delta|epsilon|theta|lambda|mu|pi|sigma|phi|omega|Gamma|Delta|Sigma|Omega)\b/,V=i=>[...i.matchAll(/class="helia-math[^"]*"[^>]*><code>([^<]*)<\/code>/g)].map(e=>e[1]),k=[{id:"metadata",title:"Title and metadata",intro:`<p>An <b>entry</b> (a "tree" in Forester's terms) is one file written in typst syntax. Its ID is its
file name; here, the tab name. <code>#helia.meta(..)</code> declares its metadata: title, authors, date,
tags, and any field its kind defines.</p>
<p>The compiler turns metadata into <b>facts</b> such as <code>title "hello" [..]</code> and
<code>tag "hello" "helia"</code>. Facts are what queries and backlinks are built from: open the
<i>Facts</i> panel to watch them change as you type.</p>`,focus:"hello",entries:{hello:`#helia.meta(
  title: [My first tree],
  date: "2026-09-24",
  tags: ("helia",),
)

Hello, *Helianthus*! This paragraph has _emphasis_ and \`code\`.

// Your turn: add  author: "Your Name"  to the metadata,
// and a second tag, like  tags: ("helia", "notes").
`},solution:{hello:`#helia.meta(
  title: [My first tree],
  author: "Ada",
  date: "2026-09-24",
  tags: ("helia", "notes"),
)

Hello, *Helianthus*! This paragraph has _emphasis_ and \`code\`.
`},checks:[{label:"The entry has a title",test:i=>m(i,"title","hello").length===1},{label:'It has an author (author: "..")',test:i=>m(i,"author","hello").length>=1},{label:"It has at least two tags",test:i=>m(i,"tag","hello").length>=2},S]},{id:"structure",title:"Headings and lists",intro:`<p>Markup is typst's: <code>= Heading</code> (more <code>=</code> for deeper levels),
<code>- bullet</code>, <code>+ numbered</code>, <code>/ Term: description</code>, <code>*strong*</code>,
<code>_emphasis_</code>. A label <code>&lt;name&gt;</code> after a heading names it, and
<code>@name</code> refers to it.</p>
<p>Labelled headings become <code>heading</code> facts and appear in the table of contents in the
page's side rail.</p>`,focus:"hello",entries:{hello:`#helia.meta(title: [Structure])

= A heading <intro>

A paragraph under the heading.

- a bullet
- another bullet

// Your turn: add a second-level heading (== ...), a numbered list
// (+ first, + second), a term list (/ Term: description),
// and a reference to the first heading with @intro.
`},solution:{hello:`#helia.meta(title: [Structure])

= A heading <intro>

A paragraph under the heading.

- a bullet
- another bullet

== Details

+ first
+ second

/ Tree: an entry of your notes.

As @intro says.
`},checks:[{label:"A labelled heading",test:i=>m(i,"heading","hello").some(e=>e.args[1]!=="")},{label:"A second-level heading (==)",test:i=>m(i,"heading","hello").some(e=>e.args[2]==="2")},{label:"A numbered list (+ item)",test:i=>/<ol[\s>]/.test(w(i,"hello"))},{label:"A term list (/ Term: ..)",test:i=>w(i,"hello").includes("helia-terms")},{label:"A reference to the heading (@intro)",test:i=>/href="#intro"/.test(w(i,"hello").split("helia-rail")[0])},S]},{id:"math",title:"Math",intro:`<p>Math is typst math: <code>$x^2$</code> inline, and with spaces inside the dollars,
<code>$ sum_(i=1)^n i $</code>, a display equation. Symbols have names (<code>alpha</code>,
<code>arrow.r</code>, <code>RR</code>), <code>_</code> and <code>^</code> make scripts, and
<code>a/b</code> is a fraction.</p>
<p><i>In this playground</i> math is shown with a small approximate renderer; <code>helia build</code>
typesets it with typst itself (as SVG), exactly as a typst document would.</p>`,focus:"hello",entries:{hello:`#helia.meta(title: [Some mathematics])

Inline math goes between dollars: $a^2 + b^2 = c^2$.

// Your turn: write a display equation (spaces inside the dollars),
// for instance  $ sum_(i=1)^n i = (n(n+1))/2 $,
// and use a Greek letter somewhere, like alpha or pi.
`},solution:{hello:`#helia.meta(title: [Some mathematics])

Inline math goes between dollars: $a^2 + b^2 = c^2$.

$ sum_(i=1)^n i = (n(n+1))/2 $

The circle constant is $pi approx 3.14159$.
`},checks:[{label:"Inline math ($..$)",test:i=>w(i,"hello").includes("helia-math-inline")},{label:"Display math ($ .. $)",test:i=>w(i,"hello").includes("helia-math-display")},{label:"A Greek letter by name",test:i=>V(w(i,"hello")).some(e=>Y.test(e))},S]},{id:"links",title:"Links and transclusion",intro:`<p>Entries link to each other by ID: <code>@pythagoras</code>, or
<code>#helia.link("pythagoras")[text]</code>. A link to a missing entry is an error, so links never
dangle. Every link is a <code>link</code> fact, and the target's page lists its <b>backlinks</b>.</p>
<p><b>Transclusion</b>, <code>#helia.transclude("id")</code> (or <code>#include "id"</code>), embeds
another entry's body, with its title as a heading: this is how notes grow into longer documents
without copying.</p>`,focus:"hello",entries:{hello:`#helia.meta(title: [Links and transclusion])

Link to another entry with @pythagoras, or with your own text:
#helia.link("pythagoras")[the theorem].

// Your turn: transclude the theorem below with
//   #helia.transclude("pythagoras")
// then add a new tab (the + button), say "euclid",
// and link to it from here.
`,pythagoras:`#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Pythagoras])

For a right triangle with legs $a$, $b$ and hypotenuse $c$,
$a^2 + b^2 = c^2$.
`},solution:{hello:`#helia.meta(title: [Links and transclusion])

Link to another entry with @pythagoras, or with your own text:
#helia.link("pythagoras")[the theorem]. See also @euclid.

#helia.transclude("pythagoras")
`,pythagoras:`#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Pythagoras])

For a right triangle with legs $a$, $b$ and hypotenuse $c$,
$a^2 + b^2 = c^2$.
`,euclid:`#helia.meta(title: [Euclid])

Author of the _Elements_.
`},checks:[{label:"hello links to pythagoras",test:i=>m(i,"link","hello","pythagoras").length>0},{label:"hello transcludes pythagoras",test:i=>m(i,"transclude","hello","pythagoras").length>0},{label:"pythagoras lists hello as a backlink",test:i=>{let e=w(i,"pythagoras"),t=e.indexOf("helia-backlinks");return t>=0&&e.slice(t).includes('data-entry="hello"')}},{label:"A third entry, linked from hello",test:(i,e)=>m(i,"link","hello").some(t=>t.args[1]!=="pythagoras"&&t.args[1]in e)},S]},{id:"macros",title:"Macros with #let",intro:`<p><code>#let</code> binds a value or defines a function; functions return content, so they
are macros. Every top-level <code>let</code> whose name does not start with <code>_</code> is
<b>exported</b>, and another entry imports it with <code>#import "macros": greet</code>.</p>
<p>Macros are ordinary values: they take named arguments with defaults (<code>#let
box(body, title: none) = ..</code>), can loop with <code>#for</code>, and are type-checked where they
are called.</p>`,focus:"hello",entries:{macros:`#helia.meta(title: [My macros])

#let greet(name) = [Hello, *#name*!]

#let squared(x) = x * x
`,hello:`#import "macros": greet
#helia.meta(title: [Using macros])

#greet("reader")

// Your turn: import squared as well, and write #squared(12).
// Then, in the macros tab, define a macro with a named argument,
// e.g.  #let note(body, title: [Note]) = [*#title.* #body]
// and use it here.
`},solution:{macros:`#helia.meta(title: [My macros])

#let greet(name) = [Hello, *#name*!]

#let squared(x) = x * x

#let note(body, title: [Note]) = [*#title.* #body]
`,hello:`#import "macros": greet, squared, note
#helia.meta(title: [Using macros])

#greet("reader") Twelve squared is #squared(12).

#note[Macros are just functions.]
`},checks:[{label:"hello imports greet",test:i=>m(i,"import","hello","macros","greet").length>0},{label:"hello uses a second macro",test:i=>new Set(m(i,"import","hello","macros").map(e=>e.args[2])).size>=2},{label:"A macro with a named argument",test:(i,e)=>Object.values(e).some(t=>/#let\s+[\w-]+\([^)]*[\w-]+\s*:/.test(t))},{label:"12 squared appears on the page",test:i=>w(i,"hello").includes("144")},S]},{id:"kinds",title:"Kinds and #show",intro:`<p>A <b>kind</b> is a type of entry: its metadata fields, the facts it adds, and its layout.
<code>#show: theorem</code> applies the base library's theorem kind to the rest of the entry.</p>
<p>You can declare your own with <code>helia.kind(..)</code>: <code>fields</code> are checked
against every entry of the kind, <code>relations</code> project fields into facts
(<code>serves "pancakes" 4</code>), and <code>layout</code> is an ordinary function from the entry
record and body to content.</p>`,focus:"hello",entries:{hello:`#helia.meta(title: [Kinds])

// Your turn: make this entry a theorem. Add, at the top:
//   #import "@base/theorem": theorem
//   #show: theorem

Every natural number is interesting.
`,kinds:`#import "@base/note": page-layout
#helia.meta(title: [A recipe kind])

#let recipe = helia.kind(
  name: "recipe",
  fields: (
    servings: (type: "number"),
  ),
  relations: (serves: ("servings",)),
  layout: (entry, body) => page-layout(entry, body,
    extra: [Serves #entry.meta.servings.]),
)
`,pancakes:`#import "kinds": recipe
#show: recipe
#helia.meta(title: [Pancakes], servings: 4)

Whisk, rest, fry.

// Your turn: add another recipe tab ("toast") that serves 2.
`},solution:{hello:`#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Kinds])

Every natural number is interesting.
`,kinds:`#import "@base/note": page-layout
#helia.meta(title: [A recipe kind])

#let recipe = helia.kind(
  name: "recipe",
  fields: (
    servings: (type: "number"),
  ),
  relations: (serves: ("servings",)),
  layout: (entry, body) => page-layout(entry, body,
    extra: [Serves #entry.meta.servings.]),
)
`,pancakes:`#import "kinds": recipe
#show: recipe
#helia.meta(title: [Pancakes], servings: 4)

Whisk, rest, fry.
`,toast:`#import "kinds": recipe
#show: recipe
#helia.meta(title: [Toast], servings: 2)

Toast the bread.
`},checks:[{label:"hello is a theorem",test:i=>m(i,"kind","hello","theorem").length>0},{label:"The recipe kind is declared",test:i=>m(i,"kind-of","recipe").length>0},{label:"pancakes is a recipe",test:i=>m(i,"kind","pancakes","recipe").length>0},{label:"A second recipe that serves 2",test:i=>m(i,"serves").some(e=>e.args[0]!=="pancakes"&&e.args[1]==="2")},S]},{id:"queries",title:"Queries",intro:`<p><code>helia.query(..)</code> runs a <b>Datalog</b> query over the facts of the whole
project and returns rows, one dictionary per answer. <code>?X -: tag ?X "helia"</code> reads "all
<code>?X</code> such that <code>tag ?X "helia"</code> holds".</p>
<p>Queries run in a second pass, after every entry's facts are known, so an index page stays up to
date by itself: tag a new entry and it appears. Relations from kinds (like <code>serves</code>) and
derived ones (<code>backlink</code>, <code>related</code>) work the same way.</p>`,focus:"index",entries:{index:`#helia.meta(title: [Index])

#let rows = helia.query("?X -: tag ?X \\"helia\\" order by ?X")
#for r in rows [
  - #helia.link(r.X)
]

// Your turn: tag another entry with "helia" (or add a new one) and watch
// it appear. Then add a second query with a limit, e.g.
//   helia.query("?X -: entry ?X order by ?X limit 2")
`,a:`#helia.meta(title: [Alpha], tags: ("helia",))
First.
`,b:`#helia.meta(title: [Beta], tags: ("helia",))
Second.
`,c:`#helia.meta(title: [Gamma], tags: ("other",))
Third.
`},solution:{index:`#helia.meta(title: [Index])

#let rows = helia.query("?X -: tag ?X \\"helia\\" order by ?X")
#for r in rows [
  - #helia.link(r.X)
]

Two entries: #helia.query("?X -: entry ?X order by ?X limit 2").map(r => r.X).join(", ")
`,a:`#helia.meta(title: [Alpha], tags: ("helia",))
First.
`,b:`#helia.meta(title: [Beta], tags: ("helia",))
Second.
`,c:`#helia.meta(title: [Gamma], tags: ("other", "helia"))
Third.
`},checks:[{label:"The index lists every entry tagged helia",test:i=>{let e=m(i,"tag",void 0,"helia").map(s=>s.args[0]),t=w(i,"index").split("helia-rail")[0];return e.length>=2&&e.every(s=>s==="index"||t.includes(`data-entry="${s}"`))}},{label:"At least three entries are tagged helia",test:i=>m(i,"tag",void 0,"helia").length>=3},{label:"A query with a limit",test:(i,e)=>/limit\s+\d/.test(e.index??"")},S]}],j=(i,e,t)=>i.checks.map(s=>{let r=!1;try{r=!!s.test(e,t)}catch{r=!1}return{label:s.label,ok:r}});function J(){try{let i=navigator.connection;return i&&i.saveData?!0:typeof matchMedia=="function"&&matchMedia("(max-width: 700px), (pointer: coarse) and (max-width: 1024px)").matches}catch{return!1}}function Z(i,e){if(typeof IntersectionObserver>"u")return e();let t=new IntersectionObserver(s=>{s.some(r=>r.isIntersecting)&&(t.disconnect(),e())},{rootMargin:"200px"});t.observe(i)}function Q(i){return i>=1e6?(i/1e6).toFixed(1)+" MB":Math.max(1,Math.round(i/1e3))+" kB"}var ee=/^[A-Za-z0-9][A-Za-z0-9._-]*$/,M=null;function te(i){return M||(M=D(new URL(i,document.baseURI))),M}function se(i,e,t){L("fxd-base",_,i),L("fxpg-css",ie+z+B,i);let s=new q(i,e??{},t);return()=>s.destroy()}var q=class{constructor(e,t,s){this.el=e;this.props=t;l(this,"helia",null);l(this,"entries",{});l(this,"active","");l(this,"lesson",null);l(this,"lessonIdx",0);l(this,"out",null);l(this,"prevFacts",new Set);l(this,"view","page");l(this,"factScope","entry");l(this,"editor");l(this,"tabs");l(this,"preview");l(this,"status");l(this,"lessonBox");l(this,"checksBox");l(this,"problemsBtn");l(this,"viewBtns",{});l(this,"schedule",R(()=>this.compile(),220));l(this,"today");l(this,"useLessons");l(this,"storageKey","");this.today=t.today??new Date().toISOString().slice(0,10),this.useLessons=t.lessons??!t.entries,this.editor=new A({value:"",label:"helia source of the selected entry",highlight:h=>this.helia?this.helia.highlight(h):u(h),onChange:h=>{this.entries[this.active]=h,this.save(),this.schedule()},onRun:()=>{this.schedule.cancel(),this.compile()}}),this.tabs=n("div",{class:"fxpg-tabs",role:"tablist","aria-label":"Entries"}),this.preview=n("div",{class:"fxpg-out",tabindex:"0","aria-label":"Preview"}),this.status=n("span",{class:"fxpg-status","aria-live":"polite"},"loading the compiler…"),this.lessonBox=n("div",{class:"fxpg-lesson"}),this.checksBox=n("ul",{class:"fxpg-checks","aria-live":"polite"});let r=n("div",{class:"fxd-bar fxpg-viewbar",role:"toolbar","aria-label":"Output"});for(let[h,x]of[["page","Page"],["facts","Facts"],["html","HTML"],["problems","Problems"]]){let E=n("button",{type:"button","aria-pressed":String(h===this.view),on:{click:()=>this.setView(h)}},x);this.viewBtns[h]=E,r.append(E)}this.problemsBtn=this.viewBtns.problems,r.append(n("span",{class:"fxd-spacer"}),this.status,n("button",{type:"button",title:"Copy a link that opens these entries",on:{click:()=>this.share()}},"Share"));let a=t.height??"30em",o=n("div",{class:"fxpg-main",style:`--fxpg-h: ${a}`},n("div",{class:"fxpg-pane fxpg-src"},n("div",{class:"fxd-bar fxpg-tabbar"},this.tabs),this.editor.root),n("div",{class:"fxpg-pane fxpg-view"},r,this.preview)),d=n("div",{class:"fxpg-help fxd-help"},n("span",{class:"fxd-kbd"},"Ctrl"),"+",n("span",{class:"fxd-kbd"},"Enter")," compile now · ",n("span",{class:"fxd-kbd"},"Tab")," indent (",n("span",{class:"fxd-kbd"},"Esc")," then ",n("span",{class:"fxd-kbd"},"Tab")," leaves the editor) · ",n("span",{class:"fxd-kbd"},"Ctrl"),"+",n("span",{class:"fxd-kbd"},"/")," comment · hover a squiggle to read it");e.classList.add("fxd","fxpg"),e.replaceChildren(...this.useLessons?[this.lessonBox]:[],n("div",{class:"fxd-panel fxpg-shell"},o),d),this.preview.addEventListener("click",h=>this.previewClick(h));let c=this.fromHash();if(c)this.useLessons=!1,this.lessonBox.remove(),this.entries=c,this.storageKey="";else if(this.useLessons){let h=t.lesson,x=0;if(typeof h=="number")x=Math.max(0,Math.min(k.length-1,h-1));else if(typeof h=="string")x=Math.max(0,k.findIndex(E=>E.id===h));else{let E=Number($.get("fxpg:lesson"));E>=0&&E<k.length&&(x=E)}this.openLesson(x,!1)}else{this.storageKey="fxpg:free:"+location.pathname+":"+JSON.stringify(Object.keys(t.entries??{}));let h=this.load();this.entries=h??{...t.entries??{hello:`#helia.meta(title: [Hello])

Hello, *Helianthus*!
`}},this.active=t.focus&&t.focus in this.entries?t.focus:Object.keys(this.entries)[0]}if(this.active||(this.active=Object.keys(this.entries)[0]),this.renderTabs(),this.editor.value=this.entries[this.active]??"",!t.wasm){this.status.textContent="",this.preview.innerHTML='<div class="fxd-errbox">The playground needs the <code>wasm</code> prop (the URL of helia.wasm).</div>';return}let f=t.wasm,p=!1,g=()=>{p||(p=!0,this.status.textContent="loading the compiler…",this.preview.replaceChildren(),te(f).then(h=>{this.helia=h,this.editor.measure(),this.editor.value=this.entries[this.active]??"",this.compile()}).catch(h=>{this.status.textContent="",this.preview.innerHTML=`<div class="fxd-errbox">Could not load the compiler: ${u(String(h&&h.message?h.message:h))}</div>`}))},v=t.load??(J()?"click":"visible");M||v==="auto"?g():v==="visible"?Z(e,g):this.offerLoad(f,g)}offerLoad(e,t){this.status.textContent="";let s=n("span",null,""),r=n("button",{type:"button",class:"fxpg-loadbtn",on:{click:()=>t()}},"Load the compiler");this.preview.replaceChildren(n("div",{class:"fxpg-load"},r,n("p",{class:"fxd-help"},"Runs the helia compiler in your browser (WebAssembly",s,").")));try{fetch(new URL(e,document.baseURI).href,{method:"HEAD"}).then(a=>{let o=Number(a.headers.get("content-length"));a.ok&&o>0&&(s.textContent=", "+Q(o))}).catch(()=>{})}catch{}}destroy(){this.schedule.cancel()}openLesson(e,t=!0){this.lessonIdx=e,this.lesson=k[e],$.set("fxpg:lesson",String(e)),this.storageKey="fxpg:lesson:"+this.lesson.id;let s=this.load();this.entries=s??{...this.lesson.entries},this.active=this.lesson.focus in this.entries?this.lesson.focus:Object.keys(this.entries)[0],this.prevFacts=new Set,this.renderLesson(),this.renderTabs(),this.editor.value=this.entries[this.active]??"",this.helia&&this.compile()}renderLesson(){let e=this.lesson,t=n("select",{"aria-label":"Lesson",on:{change:r=>this.openLesson(Number(r.target.value))}},k.map((r,a)=>n("option",{value:String(a),selected:a===this.lessonIdx},`${a+1}. ${r.title}`))),s=(r,a)=>{JSON.stringify(r)!==JSON.stringify(this.entries)&&(typeof confirm=="function"&&!confirm(`Replace your code with the ${a}?`)||(this.entries={...r},this.active in this.entries||(this.active=e.focus),this.save(),this.renderTabs(),this.editor.value=this.entries[this.active],this.compile()))};y(this.lessonBox,n("div",{class:"fxd-bar fxpg-lessonbar"},n("span",{class:"fxd-label"},`Lesson ${this.lessonIdx+1} of ${k.length}`),t,n("span",{class:"fxd-spacer"}),n("button",{type:"button",disabled:this.lessonIdx===0,on:{click:()=>this.openLesson(this.lessonIdx-1)}},"← Previous"),n("button",{type:"button",class:"fxpg-next",disabled:this.lessonIdx===k.length-1,on:{click:()=>this.openLesson(this.lessonIdx+1)}},"Next →")),n("div",{class:"fxpg-lessonbody"},n("div",{class:"fxpg-intro"},n("h3",{class:"fxpg-lessontitle"},e.title),n("div",{html:e.intro})),n("div",{class:"fxpg-goals"},n("div",{class:"fxd-label"},"Goals"),this.checksBox,n("div",{class:"fxpg-lessonbtns"},n("button",{type:"button",on:{click:()=>s(e.entries,"starter code")}},"Start over"),n("button",{type:"button",on:{click:()=>s(e.solution,"solution")}},"Show a solution"))))),this.lessonBox.className="fxd-panel fxpg-lesson"}renderChecks(){if(!this.lesson||!this.out)return;let e=j(this.lesson,this.out,this.entries),t=e.every(s=>s.ok);y(this.checksBox,...e.map(s=>n("li",{class:s.ok?"fxpg-ok":"fxpg-todo"},n("span",{class:"fxpg-mark","aria-hidden":"true"},s.ok?"✓":"○"),n("span",{class:"fxpg-visually-hidden"},s.ok?"done: ":"to do: "),s.label)),...t?[n("li",{class:"fxpg-alldone"},this.lessonIdx<k.length-1?"All goals met. On to the next lesson!":"All goals met: you have finished the lessons.")]:[]),this.lessonBox.querySelector(".fxpg-next")?.classList.toggle("fxd-primary",t)}renderTabs(){let e=Object.keys(this.entries);y(this.tabs,...e.map(t=>{let s=this.out?.diagnostics.filter(a=>a.entry===t&&a.severity==="error").length??0;return n("button",{type:"button",role:"tab",class:"fxpg-tab","aria-selected":String(t===this.active),title:s?`${s} error${s>1?"s":""}`:t,on:{click:()=>this.select(t)}},t,s?n("span",{class:"fxpg-tab-err","aria-label":`${s} errors`},String(s)):null)}),n("button",{type:"button",class:"fxpg-tab fxpg-add",title:"New entry","aria-label":"New entry",on:{click:()=>this.addEntry()}},"+"),...e.length>1?[n("button",{type:"button",class:"fxpg-tab fxpg-del",title:`Delete ${this.active}`,"aria-label":`Delete entry ${this.active}`,on:{click:()=>this.deleteEntry()}},"×")]:[])}select(e){e in this.entries&&(this.active=e,this.renderTabs(),this.editor.value=this.entries[e],this.showOutput())}addEntry(){let e=["euclid","notes","toast","draft","extra"].find(s=>!(s in this.entries))??"entry-"+(Object.keys(this.entries).length+1),t=typeof prompt=="function"?prompt("ID of the new entry (letters, digits, - . _):",e):e;if(t){if(!ee.test(t)||t in this.entries){this.status.textContent=t in this.entries?`${t} already exists`:`not a valid ID: ${t}`;return}this.entries[t]=`#helia.meta(title: [${t[0].toUpperCase()+t.slice(1)}])

`,this.save(),this.select(t),this.editor.focus(),this.compile()}}deleteEntry(){let e=this.active;typeof confirm=="function"&&!confirm(`Delete the entry ${e}?`)||(delete this.entries[e],this.active=Object.keys(this.entries)[0],this.save(),this.select(this.active),this.compile())}compile(){if(!this.helia)return;let e=this.helia.compile({entries:this.entries,today:this.today,config:{"allow-html":!1}});this.out=e;let t=e.diagnostics.filter(r=>r.severity==="error").length,s=e.diagnostics.filter(r=>r.severity==="warning").length;this.status.textContent=(e.error?`error: ${e.error}`:`${t?t+" error"+(t>1?"s":""):"no errors"}${s?`, ${s} warning${s>1?"s":""}`:""}`)+` · ${Math.round(this.helia.lastMs)} ms`,this.status.classList.toggle("fxd-err",t>0),this.problemsBtn.textContent=`Problems${e.diagnostics.length?` (${e.diagnostics.length})`:""}`,this.renderTabs(),this.showOutput(),this.renderChecks(),this.prevFacts=new Set(e.facts.map(r=>r.text))}setView(e){this.view=e;for(let[t,s]of Object.entries(this.viewBtns))s.setAttribute("aria-pressed",String(t===e));this.showOutput()}showOutput(){let e=this.out;if(!e)return;this.editor.setDiagnostics(e.diagnostics.filter(s=>s.entry===this.active&&s.from!==null).map(s=>({from:s.from,to:s.to,severity:s.severity,message:s.message,code:s.code,line:s.line??1})));let t=this.preview.scrollTop;this.view==="page"?this.showPage(e):this.view==="facts"?this.showFacts(e):this.view==="html"?y(this.preview,n("pre",{class:"fxpg-htmlsrc"},e.pages[this.active]??"")):this.showProblems(e),this.preview.scrollTop=t}showPage(e){let t=e.pages[this.active],s=n("div",{class:"fxpg-page"});s.innerHTML=t??"",s.querySelectorAll(".helia-math.helia-pending").forEach(a=>{let d=a.querySelector("code")?.textContent??"";a.classList.remove("helia-pending"),a.classList.add("fxm",a.classList.contains("helia-math-display")?"fxm-display":"fxm-inline"),a.setAttribute("role","math"),a.setAttribute("aria-label",d),a.title=d,a.innerHTML=I(d)}),s.querySelectorAll("a[href]").forEach(a=>{let o=a.getAttribute("href")??"";/^(https?:|mailto:)/.test(o)&&(a.setAttribute("target","_blank"),a.setAttribute("rel","noopener noreferrer"))}),y(this.preview,s);let r=globalThis.heliaWidgets;if(r)try{r.mountAll(s)}catch{}}previewClick(e){let t=e.target.closest?.("a[href]");if(!t||!this.preview.contains(t))return;let s=t.getAttribute("href")??"";if(/^(https?:|mailto:)/.test(s))return;e.preventDefault();let[r,a]=s.split("#"),o=t.getAttribute("data-entry")??r.replace(/\.html$/,"");o&&o in this.entries&&o!==this.active&&this.select(o),a&&this.preview.querySelector(`[id="${CSS.escape(a)}"]`)?.scrollIntoView({block:"start",behavior:"smooth"})}showFacts(e){let t=e.facts.filter(o=>this.factScope==="all"||o.args[0]===this.active||o.relation==="import"&&o.args[0]===this.active),s=new Map;for(let o of t)s.has(o.relation)||s.set(o.relation,[]),s.get(o.relation).push(o);let r=n("div",{class:"fxd-bar fxpg-factbar"},n("span",{class:"fxd-help"},`${t.length} facts`),n("span",{class:"fxd-spacer"}),n("button",{type:"button","aria-pressed":String(this.factScope==="entry"),on:{click:()=>(this.factScope="entry",this.showOutput())}},`of ${this.active}`),n("button",{type:"button","aria-pressed":String(this.factScope==="all"),on:{click:()=>(this.factScope="all",this.showOutput())}},"of every entry")),a=[];for(let[o,d]of s)a.push(n("details",{class:"fxpg-rel",open:!0},n("summary",null,n("code",null,o),n("span",{class:"fxd-help"},` ${d.length}`)),n("ul",null,d.map(c=>n("li",{class:this.prevFacts.size&&!this.prevFacts.has(c.text)?"fxpg-newfact":""},n("code",null,c.text))))));y(this.preview,r,n("p",{class:"fxd-help fxpg-factnote"},"Facts are what the compiler knows about each entry. Queries (",n("code",null,"helia.query"),") and backlinks read them. New facts are highlighted."),...a)}showProblems(e){if(!e.diagnostics.length){y(this.preview,n("div",{class:"fxd-okbox"},"No problems."));return}y(this.preview,n("ul",{class:"fxpg-problems"},e.diagnostics.map(t=>n("li",{class:`fxpg-prob-${t.severity}`},n("button",{type:"button",class:"fxpg-problink",on:{click:()=>{t.entry&&t.entry in this.entries&&(this.select(t.entry),t.from!==null&&this.editor.reveal(t.from))}}},`${t.entry??""}${t.line?`:${t.line}:${(t.col??0)+1}`:""}`)," ",n("code",{class:"fxpg-code-tag"},t.code)," ",t.message,...t.notes.map(s=>n("div",{class:"fxd-help"},s))))))}save(){this.storageKey&&$.set(this.storageKey,JSON.stringify(this.entries))}load(){if(!this.storageKey)return null;try{let e=JSON.parse($.get(this.storageKey)??"null");if(e&&typeof e=="object"&&Object.keys(e).length&&Object.values(e).every(t=>typeof t=="string"))return e}catch{}return null}share(){let e=btoa(unescape(encodeURIComponent(JSON.stringify(this.entries)))).replace(/\+/g,"-").replace(/\//g,"_"),t=location.href.split("#")[0]+"#fxpg="+e,s=()=>this.status.textContent="link copied";try{navigator.clipboard.writeText(t).then(s,()=>location.hash="fxpg="+e)}catch{location.hash="fxpg="+e}}fromHash(){let e=location.hash.match(/fxpg=([A-Za-z0-9_\-+/=%]+)/);if(!e)return null;try{let t=decodeURIComponent(escape(atob(decodeURIComponent(e[1]).replace(/-/g,"+").replace(/_/g,"/")))),s=JSON.parse(t);if(s&&typeof s=="object"&&Object.values(s).every(r=>typeof r=="string"))return s}catch{}return null}},ie=`
.fxpg-shell { overflow: hidden; }
.fxpg-load { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 0.4em; min-height: 10em; padding: 1em; text-align: center; }
.fxd .fxpg-loadbtn { font-size: 1em; padding: 0.55em 1.2em; min-height: 44px; }
.fxpg-main { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); height: var(--fxpg-h, 30em); }
.fxpg-pane { display: flex; flex-direction: column; min-height: 0; min-width: 0; }
.fxpg-src { border-right: 1px solid var(--fxd-border); }
@media (max-width: 52em) {
  .fxpg-main { grid-template-columns: minmax(0, 1fr); height: auto; }
  .fxpg-src { border-right: 0; border-bottom: 1px solid var(--fxd-border); height: var(--fxpg-h, 30em); }
  .fxpg-view { height: var(--fxpg-h, 30em); }
}
.fxpg-tabbar { padding: 0.3em 0.4em 0; border-bottom: 1px solid var(--fxd-border); gap: 0; }
.fxpg-tabs { display: flex; flex-wrap: wrap; gap: 0.15em; align-items: flex-end; }
.fxd .fxpg-tab { border-radius: var(--fxd-radius) var(--fxd-radius) 0 0; border-bottom: 0; font-family: var(--fxd-mono);
  font-size: 0.82em; padding: 0.3em 0.8em; background: transparent; margin-bottom: -1px; }
.fxd .fxpg-tab[aria-selected="true"] { background: var(--fxd-code); border-color: var(--fxd-border); font-weight: 700; }
.fxd .fxpg-tab[aria-selected="false"] { border-color: transparent; color: var(--fxd-muted); }
.fxd .fxpg-add, .fxd .fxpg-del { border-color: transparent; color: var(--fxd-muted); }
.fxpg-tab-err { display: inline-block; margin-left: 0.4em; min-width: 1.4em; padding: 0 0.3em; border-radius: 999px;
  background: var(--fxd-err); color: var(--fxd-bg); font-size: 0.8em; text-align: center; font-family: inherit; }
.fxpg-viewbar { gap: 0.25em; }
.fxpg-status { font-size: 0.8em; color: var(--fxd-muted); font-variant-numeric: tabular-nums; }
.fxpg-out { flex: 1; overflow: auto; padding: 0.4em 1em 1em; min-height: 0; }
.fxpg-out:focus-visible { outline: 2px solid var(--fxd-accent); outline-offset: -2px; }
.fxpg-page .helia-page { display: block; }
.fxpg-page .helia-rail { position: static; max-height: none; margin-top: 1.5em; border-top: 1px solid var(--fxd-border);
  padding-top: 0.8em; font-size: 0.9em; }
.fxpg-page h1:first-child, .fxpg-page .helia-header h2 { margin-top: 0.3em; }
.fxpg-htmlsrc { font: 12px/1.5 var(--fxd-mono); white-space: pre-wrap; word-break: break-word; margin: 0; }
.fxpg-rel { margin: 0.3em 0; }
.fxpg-rel summary { cursor: pointer; }
.fxpg-rel ul { margin: 0.2em 0 0.6em; padding-left: 1.2em; }
.fxpg-rel li { font-size: 0.85em; list-style: none; padding: 0.05em 0.3em; border-radius: 4px; }
.fxpg-newfact { background: var(--fxd-mark); color: #1d1d1d; animation: fxpg-flash 1.5s ease-out; }
@keyframes fxpg-flash { from { background: var(--fxd-accent); color: var(--fxd-bg); } }
.fxpg-factbar { padding-left: 0; padding-right: 0; }
.fxpg-factnote { margin: 0.4em 0; }
.fxpg-problems { list-style: none; padding: 0; margin: 0.4em 0; }
.fxpg-problems li { padding: 0.4em 0.5em; border-left: 3px solid var(--fxd-border); margin-bottom: 0.4em; font-size: 0.9em; }
.fxpg-prob-error { border-color: var(--fxd-err) !important; background: var(--fxd-errbg); }
.fxpg-prob-warning { border-color: #e0a100 !important; }
.fxd .fxpg-problink { font-family: var(--fxd-mono); font-size: 0.85em; padding: 0 0.5em; }
.fxpg-code-tag { font-weight: 700; }
.fxpg-lesson { margin-bottom: 0.8em; }
.fxpg-lessonbody { display: grid; grid-template-columns: minmax(0, 3fr) minmax(14em, 2fr); gap: 1.2em; padding: 0.4em 1em 0.9em; }
@media (max-width: 52em) { .fxpg-lessonbody { grid-template-columns: minmax(0, 1fr); } }
.fxpg-lessontitle { margin: 0.3em 0 0.2em; font-size: 1.15em; }
.fxpg-intro p { margin: 0.45em 0; }
.fxpg-goals { padding-top: 0.6em; }
.fxpg-checks { list-style: none; padding: 0; margin: 0.4em 0 0.8em; }
.fxpg-checks li { padding: 0.2em 0; display: flex; gap: 0.5em; align-items: baseline; }
.fxpg-mark { display: inline-flex; width: 1.3em; height: 1.3em; flex: none; align-items: center; justify-content: center;
  border-radius: 999px; border: 1.5px solid var(--fxd-border); font-size: 0.8em; font-weight: 700; transition: all 0.25s; }
.fxpg-ok .fxpg-mark { background: var(--fxd-ok); border-color: var(--fxd-ok); color: #fff; }
.fxpg-ok { color: var(--fxd-ok); }
.fxpg-alldone { font-weight: 700; color: var(--fxd-ok); padding-top: 0.4em !important; }
.fxpg-lessonbtns { display: flex; gap: 0.4em; flex-wrap: wrap; }
.fxpg-help { margin-top: 0.4em; }
.fxpg-visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
`;export{se as default};
