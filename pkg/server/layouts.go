package server

import (
	"fmt"

	"axctl/pkg/ipc"
)

func (s *Server) listLayouts() (ipc.Layouts, error) {
	items, err := s.bundle.Layouts.ListLayouts()
	if err != nil {
		return ipc.Layouts{}, err
	}
	if items == nil {
		items = []ipc.Layout{}
	}
	active := ""
	source := ipc.LayoutSourceDynamic
	for i, item := range items {
		if item.Current {
			active = item.Name
			items[i] = item
		}
		if item.Source == ipc.LayoutSourceStatic {
			source = ipc.LayoutSourceStatic
		}
	}
	return ipc.Layouts{
		Items:      items,
		Active:     active,
		Compositor: s.compositorName(),
		Source:     source,
	}, nil
}

func (s *Server) currentLayout() (ipc.Layout, error) {
	items, err := s.bundle.Layouts.ListLayouts()
	if err != nil {
		return ipc.Layout{}, err
	}
	for _, item := range items {
		if item.Current {
			return item, nil
		}
	}
	if len(items) > 0 {
		return items[0], nil
	}
	return ipc.Layout{}, fmt.Errorf("no layouts available")
}

func (s *Server) cycleLayout(direction int, wrap *bool) (ipc.Layout, error) {
	items, err := s.bundle.Layouts.ListLayouts()
	if err != nil {
		return ipc.Layout{}, err
	}
	if len(items) == 0 {
		return ipc.Layout{}, fmt.Errorf("no layouts available")
	}
	currentIdx := -1
	for i, item := range items {
		if item.Current {
			currentIdx = i
			break
		}
	}
	doWrap := true
	if wrap != nil {
		doWrap = *wrap
	}
	nextIdx := currentIdx + direction
	if nextIdx < 0 {
		if doWrap {
			nextIdx = len(items) - 1
		} else {
			return items[currentIdx], nil
		}
	}
	if nextIdx >= len(items) {
		if doWrap {
			nextIdx = 0
		} else {
			return items[currentIdx], nil
		}
	}
	target := items[nextIdx]
	if err := s.bundle.Layouts.SetLayout(target.Name); err != nil {
		return ipc.Layout{}, err
	}
	for i := range items {
		items[i].Current = items[i].Name == target.Name
	}
	return target, nil
}

func layoutExists(items []ipc.Layout, name string) bool {
	for _, item := range items {
		if item.Name == name {
			return true
		}
	}
	return false
}
