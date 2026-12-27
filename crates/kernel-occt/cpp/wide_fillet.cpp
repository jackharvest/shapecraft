#include "wide_fillet.hpp"

#include <BOPAlgo_GlueEnum.hxx>
#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepBndLib.hxx>
#include <BRepBuilderAPI_MakeEdge.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakeSolid.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepBuilderAPI_Sewing.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepGProp_Face.hxx>
#include <BRepLib.hxx>
#include <BRepOffsetAPI_ThruSections.hxx>
#include <BRepPrimAPI_MakeHalfSpace.hxx>
#include <BRep_Builder.hxx>
#include <BRep_Tool.hxx>
#include <Bnd_Box.hxx>
#include <GC_MakeArcOfCircle.hxx>
#include <GProp_GProps.hxx>
#include <Geom2d_Curve.hxx>
#include <Geom_Surface.hxx>
#include <Geom_TrimmedCurve.hxx>
#include <ShapeAnalysis_FreeBounds.hxx>
#include <ShapeAnalysis_Surface.hxx>
#include <ShapeFix_Face.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_HSequenceOfShape.hxx>
#include <TopTools_IndexedDataMapOfShapeListOfShape.hxx>
#include <TopTools_IndexedMapOfShape.hxx>
#include <TopTools_ListOfShape.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Face.hxx>
#include <TopoDS_Solid.hxx>
#include <TopoDS_Wire.hxx>
#include <gp_Cylinder.hxx>
#include <gp_Pln.hxx>

#include <algorithm>
#include <cmath>

namespace {

using Stop = bool (*)();

// How far the fillet may lie off the base and off the wall's far edge, in mm.
constexpr double kOff = 1e-3;

using FacesOf = TopTools_IndexedDataMapOfShapeListOfShape;

double volume(const TopoDS_Shape& s) {
  GProp_GProps p;
  BRepGProp::VolumeProperties(s, p);
  return p.Mass();
}

double area(const TopoDS_Shape& s) {
  GProp_GProps p;
  BRepGProp::SurfaceProperties(s, p);
  return p.Mass();
}

Bnd_Box box_of(const TopoDS_Shape& s) {
  Bnd_Box box;
  BRepBndLib::Add(s, box);
  box.Enlarge(kOff);
  return box;
}

// The one solid in `s`; false when there are none or several.
bool one_solid(const TopoDS_Shape& s, TopoDS_Shape& out) {
  TopTools_IndexedMapOfShape solids;
  TopExp::MapShapes(s, TopAbs_SOLID, solids);
  if (solids.Extent() != 1) return false;
  out = solids(1);
  return true;
}

// At parameter `t` of an edge of `face`: the point, the face's outward normal, and the direction into the face
// (square to the edge).
bool beside_edge(const TopoDS_Face& face, const TopoDS_Edge& edge, double t, gp_Pnt& p, gp_Vec& normal, gp_Vec& into) {
  TopoDS_Edge held;  // the edge as the face runs it
  for (TopExp_Explorer e(face, TopAbs_EDGE); e.More() && held.IsNull(); e.Next())
    if (e.Current().IsSame(edge)) held = TopoDS::Edge(e.Current());
  if (held.IsNull()) return false;
  double first, last;
  const Handle(Geom2d_Curve) on_face = BRep_Tool::CurveOnSurface(held, face, first, last);
  if (on_face.IsNull()) return false;
  const gp_Pnt2d uv = on_face->Value(t);
  BRepGProp_Face(face).Normal(uv.X(), uv.Y(), p, normal);
  gp_Vec along;
  BRepAdaptor_Curve(held).D1(t, p, along);
  if (normal.Magnitude() < 1e-12 || along.Magnitude() < 1e-12) return false;
  normal.Normalize();
  if (held.Orientation() == TopAbs_REVERSED) along.Reverse();
  into = normal.Crossed(along.Normalized());
  if (into.Magnitude() < 1e-12) return false;
  into.Normalize();
  return true;
}

// The face the ball touches. A flat or cylindrical one goes on past its edges.
class Base {
 public:
  explicit Base(const TopoDS_Face& f) : face(f), surface(BRep_Tool::Surface(f)) {
    const BRepAdaptor_Surface a(f);
    type_ = a.GetType();
    if (type_ == GeomAbs_Plane) plane_ = a.Plane();
    if (type_ == GeomAbs_Cylinder) cylinder_ = a.Cylinder();
    if (type_ != GeomAbs_Plane && type_ != GeomAbs_Cylinder) {
      any_ = new ShapeAnalysis_Surface(surface);
      return;
    }
    // Which side is outside, at a corner of the face's bounds.
    const BRepGProp_Face props(f);
    double u1, u2, v1, v2;
    props.Bounds(u1, u2, v1, v2);
    gp_Pnt p;
    gp_Vec n;
    props.Normal(u1, v1, p, n);
    const gp_Vec up = type_ == GeomAbs_Plane ? gp_Vec(plane_.Axis().Direction()) : from_axis(p);
    side_ = n.Dot(up) > 0 ? 1.0 : -1.0;
  }

  // How far `p` lies outside the surface (negative inside), and the nearest point on it.
  double distance(const gp_Pnt& p, gp_Pnt& nearest) const {
    if (type_ == GeomAbs_Plane) {
      const gp_Vec up(plane_.Axis().Direction());
      const double d = gp_Vec(plane_.Location(), p).Dot(up);
      nearest = p.Translated(up * -d);
      return d * side_;
    }
    if (type_ == GeomAbs_Cylinder) {
      const gp_Vec out = from_axis(p);
      const double d = out.Magnitude();
      nearest = d < 1e-9 ? p : p.Translated(out * (cylinder_.Radius() / d - 1.0));
      return (d - cylinder_.Radius()) * side_;
    }
    const gp_Pnt2d uv = any_->ValueOfUV(p, 1e-6);
    gp_Vec du, dv;
    surface->D1(uv.X(), uv.Y(), nearest, du, dv);
    gp_Vec n = du.Crossed(dv);
    if (face.Orientation() == TopAbs_REVERSED) n.Reverse();
    const double d = p.Distance(nearest);
    return gp_Vec(nearest, p).Dot(n) < 0 ? -d : d;
  }

  bool goes_on() const { return any_.IsNull(); }

  const TopoDS_Face face;
  const Handle(Geom_Surface) surface;

 private:
  gp_Vec from_axis(const gp_Pnt& p) const {
    const gp_Vec axis(cylinder_.Axis().Direction());
    const gp_Vec v(cylinder_.Location(), p);
    return v - axis * v.Dot(axis);
  }

  GeomAbs_SurfaceType type_;
  gp_Pln plane_;
  gp_Cylinder cylinder_;
  double side_ = 1.0;
  Handle(ShapeAnalysis_Surface) any_;
};

// An edge the ball rests on, and the wall it belongs to.
struct Rest {
  TopoDS_Edge edge;
  TopoDS_Face wall;
};

// The arc, across the fillet, of the ball that rests on the edge at `t` and touches the base. False when the ball would
// touch the wall before reaching its far edge, or can't touch the base.
bool section(const Rest& rest, const Base& base, double t, double radius, Handle(Geom_TrimmedCurve)& arc) {
  gp_Pnt on_edge;
  gp_Vec normal, into;
  if (!beside_edge(rest.wall, rest.edge, t, on_edge, normal, into)) return false;
  // The ball's center, turned about the edge from square to the wall (0) towards beyond the wall (a quarter turn).
  const auto center = [&](double turn) {
    return on_edge.Translated(normal * (radius * std::cos(turn)) - into * (radius * std::sin(turn)));
  };
  gp_Pnt on_base;
  double low = 0.0, high = M_PI / 2;
  if (base.distance(center(low), on_base) > radius + 1e-9 || base.distance(center(high), on_base) < radius) return false;
  for (int i = 0; i < 80; ++i) {
    const double mid = (low + high) / 2;
    (base.distance(center(mid), on_base) > radius ? high : low) = mid;
  }
  const gp_Pnt c = center(low);
  base.distance(c, on_base);
  gp_Vec middle = gp_Vec(c, on_edge) + gp_Vec(c, on_base);
  if (on_edge.Distance(on_base) < 1e-6 || middle.Magnitude() < 1e-9 * radius) return false;
  middle.Normalize();
  const GC_MakeArcOfCircle made(on_edge, c.Translated(middle * radius), on_base);
  if (!made.IsDone()) return false;
  arc = made.Value();
  return true;
}

// The largest distance from `face` to the true arcs between its sections, at both ends and the middle of each.
bool worst_gap(const TopoDS_Face& face, const Rest& rest, const Base& base, double first, double last, double radius,
               int sections, double& gap) {
  ShapeAnalysis_Surface surface(BRep_Tool::Surface(face));
  const int samples = std::min(2 * sections, 64) + 1;
  gap = 0.0;
  for (int i = 0; i < samples && gap <= kOff; ++i) {
    Handle(Geom_TrimmedCurve) arc;
    // Off the middle of the steps, so the samples never fall on the sections themselves.
    if (!section(rest, base, first + (last - first) * (i + 0.37) / samples, radius, arc)) return false;
    for (const double k : {0.0, 0.5, 1.0}) {
      surface.ValueOfUV(arc->Value(arc->FirstParameter() + k * (arc->LastParameter() - arc->FirstParameter())), 1e-7);
      gap = std::max(gap, surface.Gap());
    }
  }
  return true;
}

// Whether the fillet goes on the same way as the edge it rests on, from one section to the next. Where the ball's
// contact has passed the middle of a round pocket it runs backwards, and the fillet would cross itself.
bool goes_along(const Geom_TrimmedCurve& from, const Geom_TrimmedCurve& to) {
  const auto step = [&](double k) {
    return gp_Vec(from.Value(from.FirstParameter() + k * (from.LastParameter() - from.FirstParameter())),
                  to.Value(to.FirstParameter() + k * (to.LastParameter() - to.FirstParameter())));
  };
  const gp_Vec edge = step(0.0);
  return edge.Dot(step(0.5)) > 0 && edge.Dot(step(1.0)) > 0;
}

// The fillet's face along one far edge, through as many sections as it takes to lie within kOff.
bool fillet_face(const Rest& rest, const Base& base, double radius, Stop stop, TopoDS_Face& out) {
  const BRepAdaptor_Curve curve(rest.edge);
  const double first = curve.FirstParameter(), last = curve.LastParameter();
  const bool closed = BRep_Tool::IsClosed(rest.edge);
  for (int n = !closed && curve.GetType() == GeomAbs_Line ? 1 : 16; n <= 256; n *= 2) {
    BRepOffsetAPI_ThruSections through(Standard_False, n == 1, 1e-6);
    through.CheckCompatibility(Standard_False);
    TopoDS_Wire start;
    Handle(Geom_TrimmedCurve) start_arc, before;
    for (int i = 0; i <= n; ++i) {
      if (stop()) return false;
      TopoDS_Wire wire = start;  // a closed edge ends on the very wire it started with
      Handle(Geom_TrimmedCurve) arc = start_arc;
      if (!closed || i < n) {
        if (!section(rest, base, first + (last - first) * i / n, radius, arc)) return false;
        wire = BRepBuilderAPI_MakeWire(BRepBuilderAPI_MakeEdge(arc));
      }
      if (i == 0) {
        start = wire;
        start_arc = arc;
      } else if (!goes_along(*before, *arc)) {
        return false;
      }
      before = arc;
      through.AddWire(wire);
    }
    through.Build();
    if (!through.IsDone()) return false;
    TopTools_IndexedMapOfShape faces;
    TopExp::MapShapes(through.Shape(), TopAbs_FACE, faces);
    if (faces.Extent() != 1) return false;
    out = TopoDS::Face(faces(1));
    double gap;
    if (!worst_gap(out, rest, base, first, last, radius, n, gap)) return false;
    if (gap <= kOff) return true;
  }
  return false;
}

// The walls beside the loop, and the far edges the ball rests on: those of a wall that are neither in the loop, nor
// shared with another wall, nor its own seam.
bool walls_and_rests(const TopTools_IndexedMapOfShape& loop, const FacesOf& faces_of, const TopoDS_Face& base,
                     TopTools_IndexedMapOfShape& walls, std::vector<Rest>& rests) {
  for (int i = 1; i <= loop.Extent(); ++i)
    for (const TopoDS_Shape& f : faces_of.FindFromKey(loop(i)))
      if (!f.IsSame(base)) walls.Add(f);
  for (int i = 1; i <= walls.Extent(); ++i) {
    const TopoDS_Face& wall = TopoDS::Face(walls(i));
    const size_t before = rests.size();
    TopTools_IndexedMapOfShape edges;
    TopExp::MapShapes(wall, TopAbs_EDGE, edges);
    for (int j = 1; j <= edges.Extent(); ++j) {
      const TopoDS_Edge& edge = TopoDS::Edge(edges(j));
      if (loop.Contains(edge) || BRep_Tool::Degenerated(edge) || BRep_Tool::IsClosed(edge, wall)) continue;
      const TopTools_ListOfShape& sides = faces_of.FindFromKey(edge);
      const bool between =
          std::any_of(sides.begin(), sides.end(), [&](const TopoDS_Shape& f) { return !f.IsSame(wall) && walls.Contains(f); });
      if (!between) rests.push_back({edge, wall});
    }
    if (rests.size() == before) return false;
  }
  return !walls.IsEmpty();
}

// What the fillet adds, as a solid: the fillet's faces, the walls it covers, and the strip of the base under it.
bool added_material(const Base& base, const TopTools_IndexedMapOfShape& walls, const std::vector<Rest>& rests, double radius,
                    Stop stop, TopoDS_Shape& out) {
  BRepBuilderAPI_Sewing sides(kOff);
  for (const Rest& rest : rests) {
    TopoDS_Face face;
    if (!fillet_face(rest, base, radius, stop, face)) return false;
    sides.Add(face);
  }
  for (int i = 1; i <= walls.Extent(); ++i) sides.Add(walls(i).Reversed());
  sides.Perform();
  // Open along two outlines on the base: the picked loop, and where the ball touches it.
  Handle(TopTools_HSequenceOfShape) open = new TopTools_HSequenceOfShape, outlines;
  for (int i = 1; i <= sides.NbFreeEdges(); ++i) open->Append(sides.FreeEdge(i));
  if (open->IsEmpty()) return false;
  ShapeAnalysis_FreeBounds::ConnectEdgesToWires(open, kOff, Standard_False, outlines);
  if (outlines.IsNull() || outlines->Length() != 2) return false;
  TopoDS_Face strip;
  BRep_Builder builder;
  builder.MakeFace(strip, base.surface, BRep_Tool::Tolerance(base.face));
  for (int i = 1; i <= 2; ++i) builder.Add(strip, outlines->Value(i));
  ShapeFix_Face fix(strip);
  fix.FixAddNaturalBoundMode() = 0;
  fix.Perform();
  fix.FixOrientation();

  BRepBuilderAPI_Sewing all(kOff);
  all.Add(sides.SewedShape());
  all.Add(fix.Face());
  all.Perform();
  TopTools_IndexedMapOfShape shells;
  TopExp::MapShapes(all.SewedShape(), TopAbs_SHELL, shells);
  if (all.NbFreeEdges() != 0 || shells.Extent() != 1) return false;
  TopoDS_Solid solid = BRepBuilderAPI_MakeSolid(TopoDS::Shell(shells(1)));
  if (!BRepLib::OrientClosedSolid(solid) || !BRepCheck_Analyzer(solid).IsValid()) return false;
  out = solid;
  return true;
}

// Cuts the added material off at the ends of the base it reaches: flat faces across an outside edge of the base.
bool cut_at_ends(const TopTools_IndexedMapOfShape& loop, const FacesOf& faces_of, const Base& base, Stop stop,
                 TopTools_IndexedMapOfShape& ends, TopoDS_Shape& added) {
  const TopoDS_Shape whole = added;
  const Bnd_Box whole_box = box_of(whole);
  TopTools_IndexedMapOfShape edges;
  TopExp::MapShapes(base.face, TopAbs_EDGE, edges);
  for (int i = 1; i <= edges.Extent(); ++i) {
    const TopoDS_Edge& edge = TopoDS::Edge(edges(i));
    if (loop.Contains(edge) || BRep_Tool::Degenerated(edge) || BRep_Tool::IsClosed(edge, base.face)) continue;
    if (stop()) return false;
    if (box_of(edge).IsOut(whole_box)) continue;
    const BRepExtrema_DistShapeShape gap(edge, whole);
    if (!gap.IsDone()) return false;
    if (gap.Value() > kOff) continue;
    TopoDS_Face end;
    for (const TopoDS_Shape& f : faces_of.FindFromKey(edge))
      if (!f.IsSame(base.face)) end = TopoDS::Face(f);
    if (!base.goes_on() || end.IsNull()) return false;
    const BRepAdaptor_Surface flat(end);
    if (flat.GetType() != GeomAbs_Plane) return false;
    const BRepAdaptor_Curve curve(edge);
    const double middle = (curve.FirstParameter() + curve.LastParameter()) / 2;
    gp_Pnt p;
    gp_Vec up, into, out, unused;
    if (!beside_edge(base.face, edge, middle, p, up, into) || !beside_edge(end, edge, middle, p, out, unused)) return false;
    if (out.Dot(into) > -1e-6) return false;  // an inside edge: the body goes on there
    if (ends.Contains(end)) continue;
    ends.Add(end);
    const TopoDS_Face plane = BRepBuilderAPI_MakeFace(flat.Plane()).Face();
    const TopoDS_Solid beyond = BRepPrimAPI_MakeHalfSpace(plane, p.Translated(out)).Solid();
    // At an inside corner the base goes on beyond this end, and the fillet on it would be cut away too.
    BRepAlgoAPI_Common rest_of_base(base.face, beyond);
    if (!rest_of_base.IsDone() || rest_of_base.HasErrors() || area(rest_of_base.Shape()) > 1e-6 * area(base.face)) return false;
    BRepAlgoAPI_Cut op(added, beyond);
    if (!op.IsDone() || op.HasErrors() || !one_solid(op.Shape(), added)) return false;
  }
  return true;
}

// Whether nothing else of the body reaches into the added material. The join can't tell: it takes for granted that the
// two only touch.
bool clear_of_body(const TopoDS_Shape& body, const Base& base, const TopTools_IndexedMapOfShape& walls,
                   const TopTools_IndexedMapOfShape& ends, Stop stop, const TopoDS_Shape& added) {
  const Bnd_Box added_box = box_of(added);
  const double touch = 1e-6 * area(added);
  TopTools_IndexedMapOfShape faces;
  TopExp::MapShapes(body, TopAbs_FACE, faces);
  for (int i = 1; i <= faces.Extent(); ++i) {
    const TopoDS_Shape& face = faces(i);
    if (face.IsSame(base.face) || walls.Contains(face) || ends.Contains(face) || box_of(face).IsOut(added_box)) continue;
    if (stop()) return false;
    BRepAlgoAPI_Common inside(face, added);
    if (!inside.IsDone() || inside.HasErrors() || area(inside.Shape()) > touch) return false;
  }
  return true;
}

// The body with the added material joined to it.
bool joined(const TopoDS_Shape& body, const TopoDS_Shape& added, TopoDS_Shape& out) {
  TopTools_ListOfShape bodies, tools;
  bodies.Append(body);
  tools.Append(added);
  BRepAlgoAPI_Fuse op;
  op.SetArguments(bodies);
  op.SetTools(tools);
  op.SetNonDestructive(Standard_True);
  // They share faces but never cross. Without this OCCT looks for a crossing along the line where the fillet only
  // touches the base, and the result comes apart.
  op.SetGlue(BOPAlgo_GlueShift);
  op.Build();
  if (!op.IsDone() || op.HasErrors()) return false;
  op.SimplifyResult();
  if (!one_solid(op.Shape(), out) || !BRepCheck_Analyzer(out).IsValid()) return false;
  // Anything but both together: the join went wrong.
  const double body_volume = volume(body), added_volume = volume(added);
  return std::fabs(volume(out) - body_volume - added_volume) <= 1e-6 * body_volume + 1e-4 * added_volume;
}

bool fillet_on(const TopoDS_Shape& body, const TopTools_IndexedMapOfShape& loop, const FacesOf& faces_of, const TopoDS_Face& face,
               double radius, Stop stop, TopoDS_Shape& out) {
  const Base base(face);
  TopTools_IndexedMapOfShape walls, ends;
  std::vector<Rest> rests;
  TopoDS_Shape added;
  return walls_and_rests(loop, faces_of, face, walls, rests) && added_material(base, walls, rests, radius, stop, added) &&
         cut_at_ends(loop, faces_of, base, stop, ends, added) && clear_of_body(body, base, walls, ends, stop, added) && !stop() &&
         joined(body, added, out);
}

}  // namespace

bool wide_fillet(const TopoDS_Shape& body, const std::vector<TopoDS_Edge>& picked, double radius, bool (*stop)(),
                 TopoDS_Shape& out) {
  // OCCT's fillet follows the edges that run on smoothly from the picked ones.
  BRepFilletAPI_MakeFillet chain(body);
  for (const TopoDS_Edge& edge : picked) chain.Add(radius, edge);
  if (chain.NbContours() != 1 || !chain.Closed(1)) return false;
  TopTools_IndexedMapOfShape loop;
  for (int i = 1; i <= chain.NbEdges(1); ++i) loop.Add(chain.Edge(1, i));
  FacesOf faces_of;
  TopExp::MapShapesAndUniqueAncestors(body, TopAbs_EDGE, TopAbs_FACE, faces_of);
  // The base is the face along the whole loop. A single round edge has two such faces: each gets a try.
  for (const TopoDS_Shape& face : faces_of.FindFromKey(loop(1))) {
    bool all_round = true;
    for (int i = 2; i <= loop.Extent() && all_round; ++i) {
      const TopTools_ListOfShape& sides = faces_of.FindFromKey(loop(i));
      all_round = std::any_of(sides.begin(), sides.end(), [&](const TopoDS_Shape& f) { return f.IsSame(face); });
    }
    if (all_round && fillet_on(body, loop, faces_of, TopoDS::Face(face), radius, stop, out)) return true;
  }
  return false;
}
