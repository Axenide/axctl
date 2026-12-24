package server

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/applications"
)

func (s *Server) appCatalog() (*applications.Catalog, error) {
	if s.apps == nil {
		return nil, fmt.Errorf("application catalog is unavailable")
	}
	return s.apps, nil
}

func (s *Server) handleApplications(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		return catalog.List(), nil
	case "Top":
		var p struct {
			Limit int `json:"limit"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		return catalog.Top(p.Limit), nil
	case "Get":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		entry, found := catalog.Get(p.ID)
		if !found {
			return nil, fmt.Errorf("application %q not found", p.ID)
		}
		return entry, nil
	case "Resolve":
		var p struct {
			Identity string `json:"identity"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		entry, found := catalog.Resolve(p.Identity)
		if !found {
			return nil, fmt.Errorf("application %q not found", p.Identity)
		}
		return entry, nil
	case "Search":
		var p struct {
			Query string `json:"query"`
			Limit int    `json:"limit"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		return catalog.Search(p.Query, p.Limit), nil
	case "Launch":
		var p struct {
			ID       string   `json:"id"`
			ActionID string   `json:"actionId"`
			URIs     []string `json:"uris"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		return nil, catalog.Launch(p.ID, p.ActionID, p.URIs)
	case "RecordUsage":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		catalog, err := s.appCatalog()
		if err != nil {
			return nil, err
		}
		return nil, catalog.RecordUsage(p.ID)
	case "Revision":
		s.mu.RLock()
		defer s.mu.RUnlock()
		return map[string]uint64{"revision": s.appRevision}, nil
	}
	return nil, fmt.Errorf("method not found")
}

func (s *Server) handleIcons(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "Resolve":
		var p struct {
			Name  string `json:"name"`
			Size  int    `json:"size"`
			Scale int    `json:"scale"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		return map[string]string{"path": s.iconResolver.Resolve(p.Name, p.Size, p.Scale)}, nil
	case "ResolveMany":
		var p struct {
			Names []string `json:"names"`
			Size  int      `json:"size"`
			Scale int      `json:"scale"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		resolved := make(map[string]string, len(p.Names))
		for _, name := range p.Names {
			resolved[name] = s.iconResolver.Resolve(name, p.Size, p.Scale)
		}
		return resolved, nil
	case "Theme":
		return map[string]string{"name": s.iconResolver.Theme()}, nil
	}
	return nil, fmt.Errorf("method not found")
}
