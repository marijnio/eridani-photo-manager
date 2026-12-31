import { useEffect, useRef } from 'react';

export type FocusPeakingColor = 'red' | 'green' | 'cyan' | 'amber';
export type FocusPeakingSensitivity = 'low' | 'medium' | 'high';

interface FocusPeakingOverlayProps {
  imageUrl?: string;
  enabled: boolean;
  color: FocusPeakingColor;
  sensitivity: FocusPeakingSensitivity;
  className?: string;
}

const COLOR_RGB: Record<FocusPeakingColor, [number, number, number]> = {
  red: [255, 56, 76],
  green: [46, 240, 128],
  cyan: [40, 224, 255],
  amber: [255, 196, 46],
};

// Lower threshold = more sensitive (highlights softer edges too)
const SENSITIVITY_THRESHOLD: Record<FocusPeakingSensitivity, number> = {
  low: 0.24,
  medium: 0.14,
  high: 0.08,
};

const VERT_SRC = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x * 0.5 + 0.5, 0.5 - a_pos.y * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const FRAG_SRC = `#version 300 es
precision mediump float;
uniform sampler2D u_tex;
uniform vec2 u_texel;
uniform float u_threshold;
uniform vec3 u_color;
in vec2 v_uv;
out vec4 fragColor;

float luma(vec3 c) {
  return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

void main() {
  float tl = luma(texture(u_tex, v_uv + u_texel * vec2(-1.0, -1.0)).rgb);
  float tc = luma(texture(u_tex, v_uv + u_texel * vec2( 0.0, -1.0)).rgb);
  float tr = luma(texture(u_tex, v_uv + u_texel * vec2( 1.0, -1.0)).rgb);
  float ml = luma(texture(u_tex, v_uv + u_texel * vec2(-1.0,  0.0)).rgb);
  float mr = luma(texture(u_tex, v_uv + u_texel * vec2( 1.0,  0.0)).rgb);
  float bl = luma(texture(u_tex, v_uv + u_texel * vec2(-1.0,  1.0)).rgb);
  float bc = luma(texture(u_tex, v_uv + u_texel * vec2( 0.0,  1.0)).rgb);
  float br = luma(texture(u_tex, v_uv + u_texel * vec2( 1.0,  1.0)).rgb);

  float gx = -tl - 2.0 * ml - bl + tr + 2.0 * mr + br;
  float gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
  float mag = sqrt(gx * gx + gy * gy) * 0.25;

  if (mag >= u_threshold) {
    float alpha = clamp((mag - u_threshold) / (u_threshold * 1.4 + 0.05) + 0.35, 0.0, 0.95);
    fragColor = vec4(u_color, alpha);
  } else {
    fragColor = vec4(0.0);
  }
}`;

function renderWebGL2(
  canvas: HTMLCanvasElement,
  img: HTMLImageElement,
  rgb: [number, number, number],
  threshold: number,
): boolean {
  const gl = canvas.getContext('webgl2', { premultipliedAlpha: false, alpha: true });
  if (!gl) return false;

  const compile = (type: number, src: string): WebGLShader | null => {
    const sh = gl.createShader(type);
    if (!sh) return null;
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
      gl.deleteShader(sh);
      return null;
    }
    return sh;
  };

  const vs = compile(gl.VERTEX_SHADER, VERT_SRC);
  const fs = compile(gl.FRAGMENT_SHADER, FRAG_SRC);
  if (!vs || !fs) return false;

  const prog = gl.createProgram();
  if (!prog) return false;
  gl.attachShader(prog, vs);
  gl.attachShader(prog, fs);
  gl.linkProgram(prog);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    gl.deleteProgram(prog);
    return false;
  }

  gl.viewport(0, 0, canvas.width, canvas.height);
  gl.clearColor(0, 0, 0, 0);
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.useProgram(prog);

  const buf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buf);
  gl.bufferData(
    gl.ARRAY_BUFFER,
    new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]),
    gl.STATIC_DRAW,
  );
  const loc = gl.getAttribLocation(prog, 'a_pos');
  gl.enableVertexAttribArray(loc);
  gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);

  const tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  try {
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
  } catch {
    return false;
  }

  gl.uniform2f(gl.getUniformLocation(prog, 'u_texel'), 1 / canvas.width, 1 / canvas.height);
  gl.uniform1f(gl.getUniformLocation(prog, 'u_threshold'), threshold);
  gl.uniform3f(
    gl.getUniformLocation(prog, 'u_color'),
    rgb[0] / 255,
    rgb[1] / 255,
    rgb[2] / 255,
  );
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);

  gl.deleteTexture(tex);
  gl.deleteBuffer(buf);
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  gl.deleteProgram(prog);
  return true;
}

function renderCanvas2DFallback(
  canvas: HTMLCanvasElement,
  img: HTMLImageElement,
  rgb: [number, number, number],
  threshold: number,
) {
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  if (!ctx) return;
  const w = canvas.width;
  const h = canvas.height;
  ctx.clearRect(0, 0, w, h);
  ctx.drawImage(img, 0, 0, w, h);
  let srcData: ImageData;
  try {
    srcData = ctx.getImageData(0, 0, w, h);
  } catch {
    return;
  }
  const src = srcData.data;
  const out = ctx.createImageData(w, h);
  const dst = out.data;
  const lum = new Float32Array(w * h);
  for (let i = 0; i < w * h; i += 1) {
    const p = i * 4;
    lum[i] = (0.2126 * src[p] + 0.7152 * src[p + 1] + 0.0722 * src[p + 2]) / 255;
  }

  for (let y = 1; y < h - 1; y += 1) {
    for (let x = 1; x < w - 1; x += 1) {
      const idx = y * w + x;
      const gx =
        -lum[idx - w - 1] -
        2 * lum[idx - 1] -
        lum[idx + w - 1] +
        lum[idx - w + 1] +
        2 * lum[idx + 1] +
        lum[idx + w + 1];
      const gy =
        -lum[idx - w - 1] -
        2 * lum[idx - w] -
        lum[idx - w + 1] +
        lum[idx + w - 1] +
        2 * lum[idx + w] +
        lum[idx + w + 1];
      const mag = Math.sqrt(gx * gx + gy * gy) * 0.25;
      if (mag >= threshold) {
        const p = idx * 4;
        const alpha = Math.min(1, (mag - threshold) / (threshold * 1.4 + 0.05) + 0.35);
        dst[p] = rgb[0];
        dst[p + 1] = rgb[1];
        dst[p + 2] = rgb[2];
        dst[p + 3] = Math.round(alpha * 245);
      }
    }
  }
  ctx.putImageData(out, 0, 0);
}

export function FocusPeakingOverlay({
  imageUrl,
  enabled,
  color,
  sensitivity,
  className,
}: FocusPeakingOverlayProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    if (!enabled || !imageUrl) {
      const ctx = canvas.getContext('2d');
      ctx?.clearRect(0, 0, canvas.width, canvas.height);
      return;
    }

    let cancelled = false;
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      if (cancelled) return;
      const maxEdge = 1280;
      const nw = img.naturalWidth || 1000;
      const nh = img.naturalHeight || 667;
      const scale = Math.min(1, maxEdge / Math.max(nw, nh));
      canvas.width = Math.max(2, Math.round(nw * scale));
      canvas.height = Math.max(2, Math.round(nh * scale));

      const rgb = COLOR_RGB[color];
      const threshold = SENSITIVITY_THRESHOLD[sensitivity];
      const ok = renderWebGL2(canvas, img, rgb, threshold);
      if (!ok) {
        renderCanvas2DFallback(canvas, img, rgb, threshold);
      }
    };
    img.src = imageUrl;

    return () => {
      cancelled = true;
    };
  }, [imageUrl, enabled, color, sensitivity]);

  if (!enabled || !imageUrl) return null;

  return (
    <canvas
      ref={canvasRef}
      className={className ? `focus-peaking-canvas ${className}` : 'focus-peaking-canvas'}
      aria-hidden="true"
    />
  );
}
