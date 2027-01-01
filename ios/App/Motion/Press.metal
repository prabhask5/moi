#include <metal_stdlib>
using namespace metal;

// The press: a model in space, printed as silkscreen. One pass writes which plate each thing belongs to and how dark it
// is; the last one lays the plates in flat ink, each a little out of register, and sets round dots where there is shade.

struct Each { float4x4 whole, view; float4 plate; float4 how; float4 light; float4 beam; float4 more; };
// how: bias, k, star, kind (0 a thing, 1 the picture tube) · beam: half width, half height, white, - · more: time, static, fade, -
struct Spot { float4 at, size; };
struct In { packed_float3 at, normal; packed_float2 uv; };
struct Out { float4 at [[position]]; float3 normal, seen; float2 uv; };

vertex Out pressVertex(uint v [[vertex_id]], uint n [[instance_id]], device const In *in [[buffer(0)]],
                       constant Each &e [[buffer(1)]], device const Spot *spots [[buffer(2)]]) {
  Spot s = spots[n];
  float4 p = float4(float3(in[v].at) * s.size.xyz + s.at.xyz, 1);
  Out o;
  o.at = e.whole * p;
  o.seen = (e.view * p).xyz;
  o.normal = (e.view * float4(float3(in[v].normal) / s.size.xyz, 0)).xyz;
  o.uv = in[v].uv;
  return o;
}

struct Inks { half4 plates [[color(0)]]; half4 shade [[color(1)]]; };

static float hash(float2 p) { return fract(sin(dot(p, float2(127.1, 311.7))) * 43758.5453); }

fragment Inks pressFragment(Out in [[stage_in]], constant Each &e [[buffer(1)]]) {
  Inks o;
  o.plates = half4(e.plate);
  if (e.how.w > .5) {
    // the tube warms up: a point, a line, the whole screen, static that calms
    float2 u = in.uv - .5;
    float on = e.beam.x < .12 ? step(length(u * float2(1.3, 1)), e.beam.x) : step(abs(u.x), e.beam.x) * step(abs(u.y), e.beam.y);
    float2 g = in.uv * float2(26, 20);
    g = float2(.7071 * (g.x + g.y), .7071 * (g.y - g.x));
    float2 c = floor(g) + .5;
    float r = .62 * pow(hash(c + floor(e.more.x * 17)), 1.3) * e.more.y;
    float s = max(step(.5, on * e.beam.z), step(length(g - c), r) * step(abs(u.y), e.beam.y));
    if (s < .5 && e.more.z > .5) discard_fragment();
    o.shade = half4(0, s, 0, 1);
    return o;
  }
  float3 n = normalize(in.normal);
  if (dot(n, in.seen) > 0) n = -n;
  float d = 1 - max(0.0, dot(n, normalize(e.light.xyz)));
  d = e.how.x + e.how.y * pow(d, 1.35);
  o.shade = half4(clamp(d, 0.0, .94) * (1 - e.how.z), e.how.z, 0, 1);
  return o;
}

// behind the glass it is as far as far can be
struct Far { half4 plates [[color(0)]]; half4 shade [[color(1)]]; float depth [[depth(any)]]; };
fragment Far pressPortal(Out in [[stage_in]], constant Each &e [[buffer(1)]]) {
  return { half4(e.plate), half4(0, 0, 0, 1), 1 };
}

struct Sheet {
  float4 sa, sb, sd;             // how far each plate is out of register: A and L, B, the dots
  float4 a, b, l, k, d, s, veil; // the inks, and the paper with how much of it there is
  float4 show;
  float2 size, at;
  float pitch, grow, open, none;
};

vertex float4 sheetVertex(uint v [[vertex_id]]) {
  return float4(v == 1 ? 3 : -1, v == 2 ? 3 : -1, 0, 1);
}

static half4 take(texture2d<half> t, float2 q, float2 size) {
  constexpr sampler soft(filter::linear, address::clamp_to_edge);
  return t.sample(soft, float2(q.x / size.x, 1 - q.y / size.y));
}

static void lay(thread float3 &col, thread float &a, float cover, float3 ink) {
  col = mix(col, ink, cover);
  a = max(a, cover);
}

fragment half4 sheetFragment(float4 pos [[position]], constant Sheet &u [[buffer(0)]],
                             texture2d<half> P [[texture(0)]], texture2d<half> S [[texture(1)]]) {
  float2 px = float2(pos.x, u.size.y - pos.y);
  float3 col = u.veil.rgb;
  float a = u.veil.a;
  lay(col, a, take(P, px - u.sa.xy * .5 - u.sb.xy * .5, u.size).a * u.show.w, u.k.rgb);
  lay(col, a, take(P, px - u.sa.xy, u.size).r * u.show.x, u.a.rgb);
  lay(col, a, take(P, px - u.sb.xy, u.size).g * u.show.y, u.b.rgb);
  lay(col, a, take(P, px - u.sa.zw, u.size).b * u.show.z, u.l.rgb);
  float2x2 m = float2x2(float2(.70711, -.70711), float2(.70711, .70711));
  float2 g = m * (px - u.sd.xy) / u.pitch, c0 = floor(g) + .5;
  float dots = 0;
  for (int i = -1; i <= 1; i++) for (int j = -1; j <= 1; j++) {
    float2 c = c0 + float2(i, j), w = (c * u.pitch) * m;
    if (any(w < 0) || any(w > u.size)) continue;
    half4 s = take(S, w, u.size);
    float d = s.r, r = d < .06 ? 0 : d > .9 ? .76 : .12 + .6 * pow(d, .85);
    r *= u.grow * s.a;
    if (r > .02) dots = max(dots, saturate((r - length(g - c)) * u.pitch + .5));
  }
  lay(col, a, dots, u.d.rgb);
  lay(col, a, smoothstep(.35, .65, float(take(S, px - u.sb.xy * .6, u.size).g)), u.s.rgb);
  if (u.open > 0) {
    // every star opens onto what is behind
    float big = u.pitch * 1.9;
    float2 hg = m * px / big, hc = floor(hg) + .5;
    float far = length((hc * big) * m - u.at) / length(u.size) * 1.6, e = saturate(u.open * 1.9 - far);
    e = e * e * (3 - 2 * e);
    a *= 1 - saturate((.78 * e - length(hg - hc)) * big + .5) * step(.01, e);
  }
  return half4(half3(col * a), half(a));
}
