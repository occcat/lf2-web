//! `a ^ b` and `#t` are instructions of the interpreter and cannot be replaced from outside. The
//! syntax tree is public, though, so scripts are compiled with calls in their place.

use std::mem;

use piccolo::compiler::parser::{
    AssignmentTarget, BinaryOperator, Block, CallSuffix, Chunk, ConstructorField, Expression,
    FieldSuffix, ForStatement, FunctionDefinition, HeadExpression, LineAnnotated, LocalStatement,
    PrimaryExpression, RecordKey, SimpleExpression, Statement, SuffixPart, SuffixedExpression,
    UnaryOperator,
};

/// Names of the two functions. No script can spell them.
pub const POWER: &str = " ^";
pub const LENGTH: &str = " #";

/// Turns both operators into calls of local functions, which the chunk first fetches from its
/// environment under the names above.
pub fn replace_operators<S: Clone>(chunk: &mut Chunk<S>, intern: impl Fn(&str) -> S) {
    let mut rewriter = Rewriter {
        power: intern(POWER),
        length: intern(LENGTH),
        used: false,
    };
    rewriter.block(&mut chunk.block);
    if rewriter.used {
        let names = vec![rewriter.power, rewriter.length];
        let values = names.iter().cloned().map(name).collect();
        let line = chunk
            .block
            .statements
            .first()
            .map_or(chunk.block.closed_on, |statement| statement.line_number);
        let fetch = Statement::LocalStatement(LocalStatement { names, values });
        chunk
            .block
            .statements
            .insert(0, LineAnnotated::new(line, fetch));
    }
}

fn simple<S>(expression: SimpleExpression<S>) -> Expression<S> {
    Expression {
        head: Box::new(HeadExpression::Simple(expression)),
        tail: Vec::new(),
    }
}

fn suffixed<S>(primary: S, suffixes: Vec<SuffixPart<S>>) -> Expression<S> {
    simple(SimpleExpression::Suffixed(SuffixedExpression {
        primary: PrimaryExpression::Name(primary),
        suffixes,
    }))
}

fn name<S>(name: S) -> Expression<S> {
    suffixed(name, Vec::new())
}

fn call<S>(function: S, arguments: Vec<Expression<S>>) -> Expression<S> {
    let arguments = SuffixPart::Call(CallSuffix::Function(arguments));
    suffixed(function, vec![arguments])
}

struct Rewriter<S> {
    power: S,
    length: S,
    used: bool,
}

impl<S: Clone> Rewriter<S> {
    fn block(&mut self, block: &mut Block<S>) {
        for statement in &mut block.statements {
            self.statement(&mut statement.inner);
        }
        if let Some(statement) = &mut block.return_statement {
            self.expressions(&mut statement.inner.returns);
        }
    }

    fn statement(&mut self, statement: &mut Statement<S>) {
        match statement {
            Statement::If(s) => {
                self.expression(&mut s.if_part.0);
                self.block(&mut s.if_part.1);
                for (condition, block) in &mut s.else_if_parts {
                    self.expression(condition);
                    self.block(block);
                }
                if let Some(block) = &mut s.else_part {
                    self.block(block);
                }
            }
            Statement::While(s) => {
                self.expression(&mut s.condition);
                self.block(&mut s.block);
            }
            Statement::Do(block) => self.block(block),
            Statement::For(ForStatement::Numeric {
                initial,
                limit,
                step,
                body,
                ..
            }) => {
                self.expression(initial);
                self.expression(limit);
                if let Some(step) = step {
                    self.expression(step);
                }
                self.block(body);
            }
            Statement::For(ForStatement::Generic {
                arguments, body, ..
            }) => {
                self.expressions(arguments);
                self.block(body);
            }
            Statement::Repeat(s) => {
                self.block(&mut s.body);
                self.expression(&mut s.until);
            }
            Statement::Function(s) => self.function(&mut s.definition),
            Statement::LocalFunction(s) => self.function(&mut s.definition),
            Statement::LocalStatement(s) => self.expressions(&mut s.values),
            Statement::FunctionCall(s) => {
                self.suffixed(&mut s.head);
                self.call(&mut s.call);
            }
            Statement::Assignment(s) => {
                for target in &mut s.targets {
                    if let AssignmentTarget::Field(table, field) = target {
                        self.suffixed(table);
                        self.field(field);
                    }
                }
                self.expressions(&mut s.values);
            }
            Statement::Label(_) | Statement::Break | Statement::Goto(_) => {}
        }
    }

    fn expressions(&mut self, expressions: &mut [Expression<S>]) {
        for expression in expressions {
            self.expression(expression);
        }
    }

    /// The operators of `tail` apply to everything on their left, one after another.
    fn expression(&mut self, expression: &mut Expression<S>) {
        let nil = || simple(SimpleExpression::Nil);
        match &mut *expression.head {
            HeadExpression::Simple(simple) => self.simple(simple),
            HeadExpression::UnaryOperator(operator, operand) => {
                self.expression(operand);
                if *operator == UnaryOperator::Len {
                    self.used = true;
                    let operand = mem::replace(operand, nil());
                    expression.head = call(self.length.clone(), vec![operand]).head;
                }
            }
        }
        for (operator, mut operand) in mem::take(&mut expression.tail) {
            self.expression(&mut operand);
            if operator == BinaryOperator::Pow {
                self.used = true;
                let base = mem::replace(expression, nil());
                *expression = call(self.power.clone(), vec![base, operand]);
            } else {
                expression.tail.push((operator, operand));
            }
        }
    }

    fn simple(&mut self, expression: &mut SimpleExpression<S>) {
        match expression {
            SimpleExpression::TableConstructor(table) => {
                for field in &mut table.fields {
                    match field {
                        ConstructorField::Array(value) => self.expression(value),
                        ConstructorField::Record(key, value) => {
                            if let RecordKey::Indexed(key) = key {
                                self.expression(key);
                            }
                            self.expression(value);
                        }
                    }
                }
            }
            SimpleExpression::Function(definition) => self.function(definition),
            SimpleExpression::Suffixed(expression) => self.suffixed(expression),
            SimpleExpression::Float(_)
            | SimpleExpression::Integer(_)
            | SimpleExpression::String(_)
            | SimpleExpression::Nil
            | SimpleExpression::True
            | SimpleExpression::False
            | SimpleExpression::VarArgs => {}
        }
    }

    fn function(&mut self, definition: &mut FunctionDefinition<S>) {
        self.block(&mut definition.body);
    }

    fn suffixed(&mut self, expression: &mut SuffixedExpression<S>) {
        if let PrimaryExpression::GroupedExpression(inner) = &mut expression.primary {
            self.expression(inner);
        }
        for suffix in &mut expression.suffixes {
            match suffix {
                SuffixPart::Field(field) => self.field(field),
                SuffixPart::Call(call) => self.call(call),
            }
        }
    }

    fn field(&mut self, field: &mut FieldSuffix<S>) {
        if let FieldSuffix::Indexed(index) = field {
            self.expression(index);
        }
    }

    fn call(&mut self, call: &mut CallSuffix<S>) {
        match call {
            CallSuffix::Method(_, arguments) | CallSuffix::Function(arguments) => {
                self.expressions(arguments);
            }
        }
    }
}
