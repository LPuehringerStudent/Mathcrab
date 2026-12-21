"""Draw the Mathcrab app icon SVG on a 512 grid. Usage: python3 -I draw_icon.py OUT.svg [orange|dark]"""
import sys

VARIANTS = {
    # background top, background bottom, crab light, crab dark
    "orange": ("#FF8F45", "#E2540F", "#D8402A", "#A42414"),
    "dark": ("#34343A", "#1C1C20", "#FF7A2E", "#D9480F"),
}


def crab_half():
    """Left half of the crab (mirrored for the right)."""
    legs = [
        "M168 318 C128 322 96 338 78 378",
        "M172 336 C140 350 116 372 106 412",
        "M184 350 C164 370 150 396 146 432",
    ]
    out = [f'<path d="{d}" class="leg"/>' for d in legs]
    # arm from body to claw
    out.append('<path d="M160 292 C130 282 112 262 112 238" class="arm"/>')
    # claw: palm + two fingers, notch cut by the gap between them
    out.append('<ellipse cx="108" cy="208" rx="42" ry="48" transform="rotate(-14 108 208)" class="shell"/>')
    out.append('<path d="M84 180 C66 148 70 112 96 88 C100 118 104 146 112 170 Z" class="shell"/>')
    out.append('<path d="M120 172 C132 150 140 128 136 104 C152 118 160 146 150 176 Z" class="shell"/>')
    # eye stalk + eye
    out.append('<path d="M232 226 L222 168" class="stalk"/>')
    out.append('<circle cx="220" cy="156" r="25" fill="#1A1414"/>')
    out.append('<circle cx="211" cy="147" r="7.5" fill="#FFFFFF" fill-opacity=".9"/>')
    return "\n".join(out)


def svg(variant="orange"):
    bg0, bg1, c0, c1 = VARIANTS[variant]
    half = crab_half()
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
<defs>
<linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{bg0}"/><stop offset="1" stop-color="{bg1}"/></linearGradient>
<radialGradient id="shell" cx="0.42" cy="0.25" r="0.9"><stop offset="0" stop-color="{c0}"/><stop offset="1" stop-color="{c1}"/></radialGradient>
<style>
.shell{{fill:url(#shell)}}
.leg{{fill:none;stroke:{c1};stroke-width:17;stroke-linecap:round}}
.arm{{fill:none;stroke:{c1};stroke-width:22;stroke-linecap:round}}
.stalk{{fill:none;stroke:{c1};stroke-width:13;stroke-linecap:round}}
</style>
</defs>
<rect x="24" y="24" width="464" height="464" rx="104" fill="url(#bg)"/>
<ellipse cx="256" cy="430" rx="150" ry="16" fill="#000" fill-opacity=".14"/>
<g>{half}</g>
<g transform="translate(512 0) scale(-1 1)">{half}</g>
<path d="M136 312 C136 236 186 212 256 212 C326 212 376 236 376 312 C376 354 322 378 256 378 C190 378 136 354 136 312 Z" class="shell"/>
<path d="M176 250 C196 232 224 226 252 226" fill="none" stroke="#FFFFFF" stroke-opacity=".35" stroke-width="10" stroke-linecap="round"/>
<path d="M226 318 Q256 342 286 318" fill="none" stroke="#2A0E0A" stroke-width="10" stroke-linecap="round"/>
</svg>
'''


if __name__ == "__main__":
    out = sys.argv[1]
    variant = sys.argv[2] if len(sys.argv) > 2 else "orange"
    with open(out, "w") as f:
        f.write(svg(variant))
