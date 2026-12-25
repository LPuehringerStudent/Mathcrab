//! Names in expressions.

use super::{Expr, IterationBounds, ProgramStep};

enum Node<'a> {
    Expr(&'a Expr),
    Step(&'a ProgramStep),
}

impl Expr {
    /// Every name in the expression from left to right, including those it
    /// binds itself.
    pub fn mentioned_names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        let mut pending = vec![Node::Expr(self)];
        while let Some(node) = pending.pop() {
            let first_child = pending.len();
            match node {
                Node::Expr(expr) => visit_expr(expr, &mut pending, &mut names),
                Node::Step(step) => visit_step(step, &mut pending, &mut names),
            }
            // The last one comes off first.
            pending[first_child..].reverse();
        }
        names
    }
}

fn visit_expr<'a>(expr: &'a Expr, children: &mut Vec<Node<'a>>, names: &mut Vec<&'a str>) {
    match expr {
        Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => {}
        Expr::Ident(name) => names.push(name),
        Expr::Neg(inner) | Expr::Not(inner) => children.push(Node::Expr(inner)),
        Expr::Call { name, args } => {
            names.push(name);
            children.extend(args.iter().map(Node::Expr));
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            children.extend([Node::Expr(lhs), Node::Expr(rhs)]);
        }
        Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
            children.extend(items.iter().map(Node::Expr));
        }
        Expr::Range { start, next, end } => {
            children.extend([Node::Expr(start), Node::Expr(end)]);
            children.extend(next.as_deref().map(Node::Expr));
        }
        Expr::Index { target, indices } => {
            children.push(Node::Expr(target));
            children.extend(indices.iter().map(Node::Expr));
        }
        Expr::Derivative { var, order, body } | Expr::PartialDerivative { var, order, body } => {
            names.push(var);
            children.push(Node::Expr(body));
            children.extend(order.as_deref().map(Node::Expr));
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            names.push(var);
            children.extend([Node::Expr(lower), Node::Expr(upper), Node::Expr(body)]);
        }
        Expr::Summation { var, bounds, body } | Expr::Product { var, bounds, body } => {
            names.push(var);
            children.push(Node::Expr(body));
            match bounds {
                IterationBounds::Bounds { lower, upper } => {
                    children.extend([Node::Expr(lower), Node::Expr(upper)]);
                }
                IterationBounds::Range(range) => children.push(Node::Expr(range)),
            }
        }
        Expr::Gradient { vars, body } => {
            names.extend(vars.iter().map(String::as_str));
            children.push(Node::Expr(body));
        }
        Expr::Limit {
            var, target, body, ..
        } => {
            names.push(var);
            children.extend([Node::Expr(target), Node::Expr(body)]);
        }
        Expr::Program(steps) => children.extend(steps.iter().map(Node::Step)),
    }
}

fn visit_step<'a>(step: &'a ProgramStep, children: &mut Vec<Node<'a>>, names: &mut Vec<&'a str>) {
    match step {
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => {
            children.extend([Node::Expr(target), Node::Expr(expr)]);
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            children.push(Node::Expr(condition));
            children.extend(then_body.iter().map(Node::Step));
            for branch in branches {
                children.push(Node::Expr(&branch.condition));
                children.extend(branch.body.iter().map(Node::Step));
            }
            children.extend(else_body.iter().flatten().map(Node::Step));
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            names.push(var);
            children.push(Node::Expr(iterable));
            children.extend(body.iter().map(Node::Step));
        }
        ProgramStep::While { condition, body } => {
            children.push(Node::Expr(condition));
            children.extend(body.iter().map(Node::Step));
        }
        ProgramStep::Try { body, on_error } => {
            children.extend(body.iter().chain(on_error).map(Node::Step));
        }
        ProgramStep::Break | ProgramStep::Continue => {}
        ProgramStep::Return(expr) | ProgramStep::Expr(expr) => children.push(Node::Expr(expr)),
    }
}
