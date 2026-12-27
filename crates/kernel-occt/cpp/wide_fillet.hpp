#pragma once

#include <TopoDS_Edge.hxx>
#include <TopoDS_Shape.hxx>
#include <vector>

// A fillet on an inside edge whose radius uses up the wall beside it all the way round: the ball rests on the wall's
// far edge and touches the face on the other side (the base). OCCT's own fillet needs a place where the ball touches
// both faces, so it can't start here.
//
// `picked` are edges of one closed loop. False when this isn't such a case or the result doesn't check out, or
// when `stop` (asked between the steps) says so; OCCT's exceptions pass through.
bool wide_fillet(const TopoDS_Shape& body, const std::vector<TopoDS_Edge>& picked, double radius, bool (*stop)(),
                 TopoDS_Shape& out);
