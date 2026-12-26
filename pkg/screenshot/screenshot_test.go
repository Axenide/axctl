package screenshot

import (
	"image"
	"image/color"
	"testing"
)

func solidFrame(name string, x, y, lw, lh, scale int, c color.RGBA) outputFrame {
	img := image.NewRGBA(image.Rect(0, 0, lw*scale, lh*scale))
	for yy := 0; yy < img.Bounds().Dy(); yy++ {
		for xx := 0; xx < img.Bounds().Dx(); xx++ {
			img.SetRGBA(xx, yy, c)
		}
	}
	return outputFrame{
		name:    name,
		logical: Rect{X: x, Y: y, Width: lw, Height: lh},
		scale:   scale,
		img:     img,
	}
}

func TestConvertFrameArgb(t *testing.T) {
	data := []byte{
		10, 20, 30, 40, 50, 60, 70, 80, 99, 99, 99, 99,
	}
	img, err := convertFrame(data, 0, 2, 1, 12, 0, false)
	if err != nil {
		t.Fatal(err)
	}
	if got := img.RGBAAt(0, 0); got != (color.RGBA{R: 30, G: 20, B: 10, A: 40}) {
		t.Fatalf("pixel0 = %v", got)
	}
	if got := img.RGBAAt(1, 0); got != (color.RGBA{R: 70, G: 60, B: 50, A: 80}) {
		t.Fatalf("pixel1 = %v", got)
	}
}

func TestConvertFrameXrgbAndYInvert(t *testing.T) {
	data := []byte{
		1, 2, 3, 0,
		4, 5, 6, 0,
	}
	img, err := convertFrame(data, 1, 1, 2, 4, 0, true)
	if err != nil {
		t.Fatal(err)
	}
	if got := img.RGBAAt(0, 0); got != (color.RGBA{R: 6, G: 5, B: 4, A: 0xff}) {
		t.Fatalf("top = %v, want flipped bottom row", got)
	}
}

func TestConvertFrameUnsupported(t *testing.T) {
	if _, err := convertFrame(make([]byte, 64), 42, 2, 2, 8, 0, false); err == nil {
		t.Fatal("expected error for unsupported format")
	}
}

func TestRotate90CW(t *testing.T) {
	src := image.NewRGBA(image.Rect(0, 0, 2, 3))
	src.SetRGBA(0, 0, color.RGBA{R: 1, A: 0xff})
	src.SetRGBA(1, 0, color.RGBA{R: 2, A: 0xff})
	src.SetRGBA(0, 2, color.RGBA{R: 3, A: 0xff})
	got := applyTransform(src, 1)
	if got.Bounds().Dx() != 3 || got.Bounds().Dy() != 2 {
		t.Fatalf("size = %v", got.Bounds())
	}
	if got.RGBAAt(2, 0).R != 1 || got.RGBAAt(2, 1).R != 2 || got.RGBAAt(0, 0).R != 3 {
		t.Fatalf("rotated pixels wrong: (2,0)=%v (2,1)=%v (0,0)=%v", got.RGBAAt(2, 0), got.RGBAAt(2, 1), got.RGBAAt(0, 0))
	}
}

func TestComposeRegionCrossingMonitors(t *testing.T) {
	red := solidFrame("DP-1", 0, 0, 4, 4, 1, color.RGBA{R: 0xff, A: 0xff})
	blue := solidFrame("DP-2", 4, 0, 4, 4, 1, color.RGBA{B: 0xff, A: 0xff})
	img, names, err := composeRegion([]outputFrame{red, blue}, Rect{X: 2, Y: 0, Width: 4, Height: 4})
	if err != nil {
		t.Fatal(err)
	}
	if len(names) != 2 {
		t.Fatalf("names = %v", names)
	}
	if img.Bounds().Dx() != 4 || img.Bounds().Dy() != 4 {
		t.Fatalf("size = %v", img.Bounds())
	}
	if img.RGBAAt(0, 0).R != 0xff {
		t.Fatalf("left pixel = %v, want red", img.RGBAAt(0, 0))
	}
	if img.RGBAAt(3, 0).B != 0xff {
		t.Fatalf("right pixel = %v, want blue", img.RGBAAt(3, 0))
	}
}

func TestComposeRegionScaled(t *testing.T) {
	frame := solidFrame("eDP-1", 10, 20, 4, 3, 2, color.RGBA{G: 0xff, A: 0xff})
	frame.img.SetRGBA(2, 2, color.RGBA{R: 9, A: 0xff})
	img, _, err := composeRegion([]outputFrame{frame}, Rect{X: 11, Y: 21, Width: 2, Height: 1})
	if err != nil {
		t.Fatal(err)
	}
	if img.Bounds().Dx() != 4 || img.Bounds().Dy() != 2 {
		t.Fatalf("size = %v, want 4x2 at scale 2", img.Bounds())
	}
	if img.RGBAAt(0, 0).R != 9 {
		t.Fatalf("first pixel = %v, want cropped (2,2)", img.RGBAAt(0, 0))
	}
}

func TestComposeRegionNegativeOrigin(t *testing.T) {
	left := solidFrame("DP-1", -4, 0, 4, 2, 1, color.RGBA{R: 0xff, A: 0xff})
	right := solidFrame("DP-2", 0, 0, 4, 2, 1, color.RGBA{G: 0xff, A: 0xff})
	img, _, err := composeRegion([]outputFrame{left, right}, Rect{X: -2, Y: 0, Width: 4, Height: 2})
	if err != nil {
		t.Fatal(err)
	}
	if img.RGBAAt(0, 0).R != 0xff || img.RGBAAt(3, 0).G != 0xff {
		t.Fatalf("pixels = %v / %v", img.RGBAAt(0, 0), img.RGBAAt(3, 0))
	}
}

func TestComposeRegionOutside(t *testing.T) {
	frame := solidFrame("DP-1", 0, 0, 4, 4, 1, color.RGBA{A: 0xff})
	if _, _, err := composeRegion([]outputFrame{frame}, Rect{X: 100, Y: 100, Width: 5, Height: 5}); err == nil {
		t.Fatal("expected error for region outside all outputs")
	}
}

func TestComposeAllWithGap(t *testing.T) {
	a := solidFrame("DP-1", 0, 0, 4, 2, 1, color.RGBA{R: 0xff, A: 0xff})
	b := solidFrame("DP-2", 6, 0, 4, 2, 1, color.RGBA{B: 0xff, A: 0xff})
	img, names, err := composeAll([]outputFrame{a, b})
	if err != nil {
		t.Fatal(err)
	}
	if len(names) != 2 || img.Bounds().Dx() != 10 {
		t.Fatalf("names=%v size=%v", names, img.Bounds())
	}
	if got := img.RGBAAt(5, 0); got != (color.RGBA{A: 0xff}) {
		t.Fatalf("gap pixel = %v, want opaque black", got)
	}
}

func TestLogicalDimension(t *testing.T) {
	if got := logicalDimension(3840, 2); got != 1920 {
		t.Fatalf("got %d", got)
	}
	if got := logicalDimension(2560, 1); got != 2560 {
		t.Fatalf("got %d", got)
	}
}
