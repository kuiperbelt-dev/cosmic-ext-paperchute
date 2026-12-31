// PP-OCR line finding and recognition on ONNX Runtime, speaking Paperchute's reader protocol
// (docs/READERS.md): ppocr DET REC DICT [SIDE] [THREADS]. The line finding and box steps are
// this program's own, not PaddleOCR's code.
// SPDX-License-Identifier: GPL-3.0-only
#include <onnxruntime_cxx_api.h>
#include <png.h>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <fstream>
#include <iostream>
#include <numeric>
#include <string>
#include <vector>

struct Image { int w, h; std::vector<uint8_t> p;
  float at(float x, float y) const {
    x = std::clamp(x, 0.f, w - 1.f); y = std::clamp(y, 0.f, h - 1.f);
    int x0 = x, y0 = y, x1 = std::min(x0 + 1, w - 1), y1 = std::min(y0 + 1, h - 1);
    float fx = x - x0, fy = y - y0;
    return (p[y0*w+x0]*(1-fx) + p[y0*w+x1]*fx)*(1-fy) + (p[y1*w+x0]*(1-fx) + p[y1*w+x1]*fx)*fy;
  } };
// A rectangle: center, direction along the line, length and height.
struct Box { float cx, cy, ux, uy, len, hi; };

static std::vector<float> run(Ort::Session &s, std::vector<float> &in, int h, int w, std::vector<int64_t> &shape) {
  auto mem = Ort::MemoryInfo::CreateCpu(OrtArenaAllocator, OrtMemTypeDefault);
  int64_t dims[4] = {1, 3, h, w};
  auto tensor = Ort::Value::CreateTensor<float>(mem, in.data(), in.size(), dims, 4);
  Ort::AllocatorWithDefaultOptions alloc;
  auto iname = s.GetInputNameAllocated(0, alloc), oname = s.GetOutputNameAllocated(0, alloc);
  const char *i = iname.get(), *o = oname.get();
  auto out = s.Run(Ort::RunOptions{nullptr}, &i, &tensor, 1, &o, 1);
  auto info = out[0].GetTensorTypeAndShapeInfo();
  shape = info.GetShape();
  float *d = out[0].GetTensorMutableData<float>();
  return std::vector<float>(d, d + info.GetElementCount());
}

int main(int argc, char **argv) {
  if (argc < 4) return 2;
  int side = argc > 4 ? std::stoi(argv[4]) : 2560, threads = argc > 5 ? std::stoi(argv[5]) : 4;
  std::string asked((std::istreambuf_iterator<char>(std::cin)), {});
  auto at = asked.find("\"picture\":\""); if (at == std::string::npos) return 3;
  at += 11; std::string path = asked.substr(at, asked.find('"', at) - at);
  png_image png; std::memset(&png, 0, sizeof png); png.version = PNG_IMAGE_VERSION;
  if (!png_image_begin_read_from_file(&png, path.c_str())) return 4;
  png.format = PNG_FORMAT_GRAY;
  Image img{(int)png.width, (int)png.height, std::vector<uint8_t>(png.width * png.height)};
  if (!png_image_finish_read(&png, nullptr, img.p.data(), 0, nullptr)) return 4;
  std::vector<std::string> dict; { std::ifstream f(argv[3]); for (std::string l; std::getline(f, l);) dict.push_back(l); }

  Ort::Env env(ORT_LOGGING_LEVEL_ERROR, "ppocr");
  Ort::SessionOptions opt; opt.SetIntraOpNumThreads(threads); opt.SetInterOpNumThreads(1);
  opt.SetGraphOptimizationLevel(GraphOptimizationLevel::ORT_ENABLE_ALL);
  Ort::Session det(env, argv[1], opt), rec(env, argv[2], opt);

  // Detection.
  float scale = std::min(1.f, (float)side / std::max(img.w, img.h));
  int w = std::max(32, (int)std::lround(img.w * scale / 32) * 32), h = std::max(32, (int)std::lround(img.h * scale / 32) * 32);
  float sx = (float)img.w / w, sy = (float)img.h / h;
  const float mean[3] = {0.485f, 0.456f, 0.406f}, dev[3] = {0.229f, 0.224f, 0.225f};
  std::vector<float> in((size_t)3 * w * h);
  for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) {
    // The average of the pixels each one stands for, so that thin strokes are not lost.
    float sum = 0; int n = std::max(1, (int)std::ceil(sx));
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) sum += img.at((x + (i + .5f) / n) * sx - .5f, (y + (j + .5f) / n) * sy - .5f);
    float v = sum / (n * n) / 255.f;
    for (int c = 0; c < 3; c++) in[(size_t)c * w * h + y * w + x] = (v - mean[c]) / dev[c];
  }
  std::vector<int64_t> shape;
  auto prob = run(det, in, h, w, shape);
  std::vector<uint8_t> seen(w * h, 0);
  std::vector<Box> boxes;
  for (int start = 0; start < w * h; start++) {
    if (seen[start] || prob[start] <= 0.2f) continue;
    std::vector<int> part{start}; seen[start] = 1;
    for (size_t k = 0; k < part.size(); k++) {
      int x = part[k] % w, y = part[k] / w;
      for (int dy = -1; dy <= 1; dy++) for (int dx = -1; dx <= 1; dx++) {
        int a = x + dx, b = y + dy;
        if (a < 0 || b < 0 || a >= w || b >= h || seen[b*w+a] || prob[b*w+a] <= 0.2f) continue;
        seen[b*w+a] = 1; part.push_back(b*w+a);
      }
    }
    if (part.size() < 10) continue;
    double score = 0, mx = 0, my = 0;
    for (int i : part) { score += prob[i]; mx += (i % w + .5) * sx; my += (i / w + .5) * sy; }
    score /= part.size(); mx /= part.size(); my /= part.size();
    if (score < 0.45) continue;
    double xx = 0, yy = 0, xy = 0;
    for (int i : part) { double a = (i % w + .5) * sx - mx, b = (i / w + .5) * sy - my; xx += a*a; yy += b*b; xy += a*b; }
    double angle = 0.5 * std::atan2(2 * xy, xx - yy);
    // A shape about as high as it is long has no direction of its own.
    if (std::abs(angle) > 0.5) angle = 0;
    float ux = std::cos(angle), uy = std::sin(angle), lo = 1e9, hi = -1e9, top = 1e9, bottom = -1e9;
    for (int i : part) {
      float a = (i % w + .5f) * sx - mx, b = (i / w + .5f) * sy - my, l = a*ux + b*uy, t = -a*uy + b*ux;
      lo = std::min(lo, l); hi = std::max(hi, l); top = std::min(top, t); bottom = std::max(bottom, t);
    }
    float len = hi - lo + sx, tall = bottom - top + sy, grow = len * tall * 1.4f / (2 * (len + tall));
    float ml = (lo + hi) / 2, mt = (top + bottom) / 2;
    boxes.push_back({(float)mx + ml*ux - mt*uy, (float)my + ml*uy + mt*ux, ux, uy, len + 2*grow, tall + 2*grow});
  }
  // Reading order: rows from the top, each from the left.
  std::sort(boxes.begin(), boxes.end(), [](const Box &a, const Box &b) { return a.cy < b.cy; });
  for (size_t i = 0; i + 1 < boxes.size(); i++)
    for (size_t j = i + 1; j > 0 && std::abs(boxes[j].cy - boxes[j-1].cy) < 0.4f * boxes[j].hi && boxes[j].cx < boxes[j-1].cx; j--)
      std::swap(boxes[j], boxes[j-1]);

  // Recognition, one line at a time.
  std::string out = "{\"version\":1,\"words\":["; bool first = true; int line = 0;
  for (const Box &b : boxes) {
    float k = 48.f / b.hi;
    int cw = std::clamp((int)std::ceil(b.len * k), 16, 3200), pw = std::max(cw, 320);
    std::vector<float> crop((size_t)3 * 48 * pw, 0.f);
    int n = std::max(1, (int)std::ceil(1 / k));
    for (int y = 0; y < 48; y++) for (int x = 0; x < cw; x++) {
      float sum = 0;
      for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
        float l = (x + (i + .5f) / n) / cw * b.len - b.len / 2, t = (y + (j + .5f) / n) / 48 * b.hi - b.hi / 2;
        sum += img.at(b.cx + l*b.ux - t*b.uy - .5f, b.cy + l*b.uy + t*b.ux - .5f);
      }
      float v = (sum / (n * n) / 255.f - .5f) / .5f;
      for (int c = 0; c < 3; c++) crop[(size_t)c * 48 * pw + y * pw + x] = v;
    }
    auto p = run(rec, crop, 48, pw, shape);
    int steps = shape[1], classes = shape[2];
    std::string word; int from = -1, to = 0, count = 0; float sure = 0; int last = 0; bool any = false;
    auto flush = [&]() {
      if (word.empty()) return;
      float stride = (float)pw / steps / cw * b.len;
      float l0 = std::max(0.f, from * stride - stride / 2) - b.len / 2, l1 = std::min(b.len, (to + 1) * stride + stride / 2) - b.len / 2;
      float xs[4], ys[4]; int i = 0;
      for (float l : {l0, l1}) for (float t : {-b.hi / 2, b.hi / 2}) { xs[i] = b.cx + l*b.ux - t*b.uy; ys[i] = b.cy + l*b.uy + t*b.ux; i++; }
      int left = std::clamp((int)*std::min_element(xs, xs+4), 0, img.w - 1), top = std::clamp((int)*std::min_element(ys, ys+4), 0, img.h - 1);
      int wide = std::max(1, (int)*std::max_element(xs, xs+4) - left), high = std::max(1, (int)*std::max_element(ys, ys+4) - top);
      out += std::string(first ? "" : ",") + "{\"left\":" + std::to_string(left) + ",\"top\":" + std::to_string(top) +
        ",\"width\":" + std::to_string(wide) + ",\"height\":" + std::to_string(high) + ",\"text\":\"" + word +
        "\",\"line\":" + std::to_string(line) + ",\"confidence\":" + std::to_string(std::min(1.f, sure / count)) + "}";
      first = false; any = true; word.clear(); from = -1; count = 0; sure = 0;
    };
    for (int t = 0; t < steps; t++) {
      const float *row = &p[(size_t)t * classes];
      int best = std::max_element(row, row + classes) - row;
      if (best != 0 && best != last) {
        // The class after the dictionary's last is the space, as is the ideographic one.
        std::string c = best - 1 < (int)dict.size() ? dict[best-1] : " ";
        if (c == " " || c == "\xe3\x80\x80") flush();
        else {
          if (from < 0) from = t;
          to = t; sure += row[best]; count++;
          if (c == "\"" || c == "\\") word += '\\';
          word += c;
        }
      }
      last = best;
    }
    flush();
    if (any) line++;
  }
  std::cout << out << "]}";
}
