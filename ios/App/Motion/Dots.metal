#include <metal_stdlib>
#include <SwiftUI/SwiftUI_Metal.h>
using namespace metal;

// Dots that change while one looks: what waits, what swells, and graphs. They stand in rows turned by 45 degrees, where
// PrintInk.swift sets them too.

static float outs(float t) { t = 1 - saturate(t); return 1 - t * t * t; }
static float boths(float t) { t = saturate(t); float u = 2 - 2 * t; return t < .5 ? 4 * t * t * t : 1 - u * u * u / 2; }
static float radiusOf(float d, float pitch) {
  return d < .05 ? 0 : d > .93 ? .76 * pitch : pitch * (.12 + .6 * pow(d, .85));
}
static float cover(float r, float2 away, float scale) {
  return r < .18 ? 0 : saturate((r - length(away)) * scale + .5);
}

/// The dots of a print: `dev` how far its picture has come out of the even ones, `puff` how far a swell has gone (below 0: none).
[[ stitchable ]] half4 printDots(float2 pos, half4 none, float2 size, float2 middle, float side, float pitch, float ms,
                                 float dev, float puff, float scale, half4 ink, texture2d<half> picture) {
  constexpr sampler soft(filter::linear, address::clamp_to_edge);
  float s = pitch * M_SQRT1_2_F, all = 0, reach = length(size);
  int2 at = int2(floor(pos / s));
  for (int j = -1; j <= 2; j++) for (int i = -1; i <= 2; i++) {
    int2 k = at + int2(i, j);
    if ((k.x + k.y) & 1) continue;
    float2 g = float2(k) * s, u = (g - middle) / side + .5;
    float d = any(u < 0) || any(u > 1) ? 0 : float(picture.sample(soft, u).r);
    float far = length(g) / reach, r = radiusOf(d, pitch);
    if (dev < 1) r = mix(pitch * (.27 + .07 * sin((g.x + g.y) / 26 - ms / 260)), r, boths(dev * 1.6 - far * .6));
    if (puff >= 0) { float q = far * 1.25 - puff * 1.5 + .15; r *= 1 + .55 * exp(-q * q * 90); }
    all = max(all, cover(r, pos - g, scale));
  }
  return ink * half(all);
}

/// Even dots with a light that runs through them: the shape of what is not there yet.
[[ stitchable ]] half4 evenDots(float2 pos, half4 none, float2 size, float ms, float scale, half4 ink) {
  float2 cell = pos / 8, near = (fract(cell) - .5) * 8, other = (fract(cell + .5) - .5) * 8;
  float a = max(cover(1.7, near, scale), cover(1.7, other, scale));
  float x = (pos.x + pos.y * .27) / max(size.x, 1.0), light = fract(ms / 1800) * 2.2 - .6;
  return ink * half(a * (.55 - .36 * exp(-pow((x - light) * 5, 2.0))));
}

static float heightAt(device const float *ys, int n, float u) {
  float q = saturate(u) * (n - 1);
  int i = min(n - 2, int(q));
  float a = ys[i], b = ys[i + 1];
  return a < 0 || b < 0 ? (q - i < .5 ? a : b) : mix(a, b, q - i);
}

/// A graph: its screen of dots stands still, and the value goes through it. A value below 0: nobody measured.
[[ stitchable ]] half4 graphDots(float2 pos, half4 none, float2 size, float ms, float dev, float puff, float finger, float scale,
                                 device const float *ys, int n, half4 under, half4 low, half4 top) {
  const float pitch = 6.4;
  half4 all = half4(0);
  float end = outs((dev - .25) / .75);
  if (end > 0) {
    float2 p = pos - float2(2.6, 2.2);
    float u = p.x / size.x, y = heightAt(ys, n, u);
    if (u >= 0 && u <= end && y >= 0) all = under * half(saturate((p.y - (1 - y) * size.y) * scale + .5));
  }
  float s = pitch * M_SQRT1_2_F, a = 0, b = 0;
  int2 at = int2(floor(pos / s));
  for (int j = -1; j <= 2; j++) for (int i = -1; i <= 2; i++) {
    int2 k = at + int2(i, j);
    if ((k.x + k.y) & 1) continue;
    float2 g = float2(k) * s;
    float u = g.x / size.x, y = heightAt(ys, n, u), line = size.y - y * size.y;
    float q = (g.y - line) / max(1.0, size.y - line);
    float on = y < 0 ? 0 : boths(((g.y - line) / pitch + .8) / 1.5);
    float r = mix(.5, pitch * (.62 - .4 * pow(saturate(q), .7)), on);
    float sea = .5 + .5 * sin(g.x / 30 - ms / 330 + 1.3 * sin(g.y / 34 + ms / 900));
    r = mix(pitch * (.15 + .3 * sea * sea * (.35 + .65 * g.y / size.y)), r, outs(dev * 1.7 - u * .7));
    if (puff >= 0) { float z = abs(1 - u) * 1.2 - puff * 1.6 + .1; r *= 1 + .5 * exp(-z * z * 60); }
    if (finger >= 0 && abs(g.x - finger * size.x) < pitch * .6 && on > .5) r = max(r, pitch * .5);
    float c = r < .18 ? 0 : saturate((r - length(pos - g)) * scale + .5);
    if (on > .5 && q < .16 + 3 * pitch / size.y) b = max(b, c); else a = max(a, c);
  }
  all = mix(all, low, half(a));
  return mix(all, top, half(b));
}

static float grayAt(texture2d<half> t, float2 p, float2 size) {
  constexpr sampler soft(filter::linear, address::clamp_to_zero);
  return t.sample(soft, p / size).r;
}

/// What a rubber stamp leaves: pink ink under dots, and `wet` while it still spreads. Dry: dots alone.
[[ stitchable ]] half4 stampInk(float2 pos, half4 none, float2 size, float wet, float dry, float scale, half4 pink, half4 ink,
                                texture2d<half> mark) {
  const float pitch = 2.9;
  half4 all = half4(0);
  float s = pitch * M_SQRT1_2_F, dots = 0, holes = 0;
  int2 at = int2(floor(pos / s));
  for (int j = -1; j <= 2; j++) for (int i = -1; i <= 2; i++) {
    int2 n = at + int2(i, j);
    if ((n.x + n.y) & 1) continue;
    float2 g = float2(n) * s;
    float q = pitch * .32, k = (grayAt(mark, g, size) * 2 + grayAt(mark, g - float2(q, 0), size) + grayAt(mark, g + float2(q, 0), size)
      + grayAt(mark, g - float2(0, q), size) + grayAt(mark, g + float2(0, q), size)) / 6;
    if (k < .12) continue;
    float v = sin(g.x * 12.9898 + g.y * 78.233) * 43758.5453, r = v - floor(v), slope = g.x / size.x * .55 + g.y / size.y * .45;
    float d = dry > .5 ? k * (.6 + .34 * slope) * (r < .05 ? .4 : 1) : k * (.1 + .86 * slope);
    float big = min(pitch * .72, radiusOf(d, pitch) * (1 + .45 * wet)), away = length(pos - g);
    if (big > .16) dots = max(dots, saturate((big - away) * scale + .5));
    if (r < .1 * (1 - wet) && k > .8) holes = max(holes, saturate((pitch * .36 - away) * scale + .5));
  }
  if (dry < .5) all = pink * half(grayAt(mark, pos - (1 + 3.5 * wet) * float2(1.5, 1.1), size) * (1 - holes));
  return mix(all, ink, half(dots));
}
