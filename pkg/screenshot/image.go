package screenshot

import (
	"fmt"
	"image"
	"image/color"
	"image/draw"
	"math"
)

// wl_shm formats: 0 = argb8888, 1 = xrgb8888 (both B,G,R,A in memory).
func convertFrame(data []byte, format uint32, width, height, stride int, transform int32, yInvert bool) (*image.RGBA, error) {
	if format != 0 && format != 1 {
		return nil, fmt.Errorf("unsupported screencopy buffer format %d", format)
	}
	if width <= 0 || height <= 0 || stride < width*4 || len(data) < stride*height {
		return nil, fmt.Errorf("invalid screencopy buffer %dx%d stride %d", width, height, stride)
	}
	straight := image.NewRGBA(image.Rect(0, 0, width, height))
	for y := 0; y < height; y++ {
		srcY := y
		if yInvert {
			srcY = height - 1 - y
		}
		row := data[srcY*stride:]
		dst := straight.Pix[y*straight.Stride:]
		for x := 0; x < width; x++ {
			dst[x*4+0] = row[x*4+2]
			dst[x*4+1] = row[x*4+1]
			dst[x*4+2] = row[x*4+0]
			if format == 0 {
				dst[x*4+3] = row[x*4+3]
			} else {
				dst[x*4+3] = 0xff
			}
		}
	}
	return applyTransform(straight, transform), nil
}

func applyTransform(src *image.RGBA, transform int32) *image.RGBA {
	if transform == 0 {
		return src
	}
	img := src
	if transform >= 4 {
		img = flipHorizontal(img)
	}
	switch transform % 4 {
	case 1:
		return rotate90CW(img)
	case 2:
		return rotate180(img)
	case 3:
		return rotate270CW(img)
	}
	return img
}

func remap(src *image.RGBA, dstW, dstH int, mapFn func(x, y int) (int, int)) *image.RGBA {
	dst := image.NewRGBA(image.Rect(0, 0, dstW, dstH))
	for y := 0; y < src.Bounds().Dy(); y++ {
		for x := 0; x < src.Bounds().Dx(); x++ {
			dx, dy := mapFn(x, y)
			copy(dst.Pix[dy*dst.Stride+dx*4:], src.Pix[y*src.Stride+x*4:y*src.Stride+x*4+4])
		}
	}
	return dst
}

func flipHorizontal(src *image.RGBA) *image.RGBA {
	w, h := src.Bounds().Dx(), src.Bounds().Dy()
	return remap(src, w, h, func(x, y int) (int, int) { return w - 1 - x, y })
}

func rotate90CW(src *image.RGBA) *image.RGBA {
	w, h := src.Bounds().Dx(), src.Bounds().Dy()
	return remap(src, h, w, func(x, y int) (int, int) { return h - 1 - y, x })
}

func rotate180(src *image.RGBA) *image.RGBA {
	w, h := src.Bounds().Dx(), src.Bounds().Dy()
	return remap(src, w, h, func(x, y int) (int, int) { return w - 1 - x, h - 1 - y })
}

func rotate270CW(src *image.RGBA) *image.RGBA {
	w, h := src.Bounds().Dx(), src.Bounds().Dy()
	return remap(src, h, w, func(x, y int) (int, int) { return y, w - 1 - x })
}

func intersect(a, b Rect) (Rect, bool) {
	x := max(a.X, b.X)
	y := max(a.Y, b.Y)
	right := min(a.X+a.Width, b.X+b.Width)
	bottom := min(a.Y+a.Height, b.Y+b.Height)
	if right <= x || bottom <= y {
		return Rect{}, false
	}
	return Rect{X: x, Y: y, Width: right - x, Height: bottom - y}, true
}

func scaledRound(v int, scale int) int {
	return int(math.Round(float64(v) * float64(scale)))
}

type placement struct {
	img *image.RGBA
	dx  int
	dy  int
}

func stitch(parts []placement) *image.RGBA {
	w, h := 0, 0
	for _, p := range parts {
		w = max(w, p.dx+p.img.Bounds().Dx())
		h = max(h, p.dy+p.img.Bounds().Dy())
	}
	canvas := image.NewRGBA(image.Rect(0, 0, w, h))
	draw.Draw(canvas, canvas.Bounds(), &image.Uniform{color.RGBA{R: 0, G: 0, B: 0, A: 0xff}}, image.Point{}, draw.Src)
	for _, p := range parts {
		draw.Draw(canvas, image.Rectangle{Min: image.Point{X: p.dx, Y: p.dy}, Max: image.Point{X: p.dx + p.img.Bounds().Dx(), Y: p.dy + p.img.Bounds().Dy()}}, p.img, image.Point{}, draw.Src)
	}
	return canvas
}

func physicalCrop(frame outputFrame, logical Rect) *image.RGBA {
	scale := frame.scale
	if scale <= 0 {
		scale = 1
	}
	px := scaledRound(logical.X-frame.logical.X, scale)
	py := scaledRound(logical.Y-frame.logical.Y, scale)
	pw := scaledRound(logical.Width, scale)
	ph := scaledRound(logical.Height, scale)
	bounds := frame.img.Bounds()
	if px < 0 {
		pw += px
		px = 0
	}
	if py < 0 {
		ph += py
		py = 0
	}
	if px+pw > bounds.Dx() {
		pw = bounds.Dx() - px
	}
	if py+ph > bounds.Dy() {
		ph = bounds.Dy() - py
	}
	if pw <= 0 || ph <= 0 {
		return nil
	}
	crop := image.NewRGBA(image.Rect(0, 0, pw, ph))
	draw.Draw(crop, crop.Bounds(), frame.img, image.Point{X: px, Y: py}, draw.Src)
	return crop
}

func composeRegion(frames []outputFrame, region Rect) (*image.RGBA, []string, error) {
	var parts []placement
	var names []string
	for _, frame := range frames {
		inter, ok := intersect(frame.logical, region)
		if !ok {
			continue
		}
		crop := physicalCrop(frame, inter)
		if crop == nil {
			continue
		}
		scale := frame.scale
		if scale <= 0 {
			scale = 1
		}
		parts = append(parts, placement{
			img: crop,
			dx:  scaledRound(inter.X-region.X, scale),
			dy:  scaledRound(inter.Y-region.Y, scale),
		})
		names = append(names, frame.name)
	}
	if len(parts) == 0 {
		return nil, nil, fmt.Errorf("region %v does not intersect any output", region)
	}
	return stitch(parts), names, nil
}

func composeAll(frames []outputFrame) (*image.RGBA, []string, error) {
	if len(frames) == 0 {
		return nil, nil, fmt.Errorf("no outputs to capture")
	}
	minX, minY := frames[0].logical.X, frames[0].logical.Y
	for _, f := range frames[1:] {
		minX = min(minX, f.logical.X)
		minY = min(minY, f.logical.Y)
	}
	var parts []placement
	var names []string
	for _, frame := range frames {
		scale := frame.scale
		if scale <= 0 {
			scale = 1
		}
		parts = append(parts, placement{
			img: frame.img,
			dx:  scaledRound(frame.logical.X-minX, scale),
			dy:  scaledRound(frame.logical.Y-minY, scale),
		})
		names = append(names, frame.name)
	}
	return stitch(parts), names, nil
}
