/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * How the check of the running page reads a node.
 *
 * A form gives its field in place of a property of its own that the field is
 * named as, and a document an image or a form in it, so `form.parentNode`
 * may be a field, whose parent is the form. A script of the page may call a
 * class of its own `Node`, too. So each property is read as the platform
 * made it, which an element that holds nothing tells.
 *
 * @module
 */

/** The properties read of a node. */
type Properties = Pick<
  Element,
  | 'isConnected'
  | 'lastChild'
  | 'localName'
  | 'nextElementSibling'
  | 'nodeType'
  | 'parentElement'
  | 'parentNode'
  | 'previousElementSibling'
  | 'previousSibling'
  | 'shadowRoot'
>

/** The `nodeType` of an element, of a text, and of a fragment, which a shadow root is one of. */
const ELEMENT = 1
const TEXT = 3
const FRAGMENT = 11

/** Whether a node is in a page. */
export const isConnected = reader('isConnected')

/** The last node in a node. */
export const lastChild = reader('lastChild')

/** The name of an element, without a prefix. */
export const localName = reader('localName')

/** The element after an element, in what holds both. */
export const nextElementSibling = reader('nextElementSibling')

/** The element a node is right in. */
export const parentElement = reader('parentElement')

/** The node a node is right in. */
export const parentNode = reader('parentNode')

/** The element before an element, in what holds both. */
export const previousElementSibling = reader('previousElementSibling')

/** The node before a node, in what holds both. */
export const previousSibling = reader('previousSibling')

/** The shadow root of an element, unless it is closed. */
export const shadowRoot = reader('shadowRoot')

const nodeType = reader('nodeType')

/** What gives an attribute of an element. */
const getAttribute = given('getAttribute')

/**
 * The value of an attribute of an element.
 *
 * @param element - The element.
 * @param name - The attribute's name.
 * @returns The value, or `null` when the element has none.
 */
export function attribute(element: Element, name: string): string | null {
  return (getAttribute().value as Element['getAttribute']).call(element, name)
}

/**
 * The element an ID names in a document or a shadow root: the first one that
 * has it.
 *
 * @param root - The document or the shadow root.
 * @param id - The ID.
 * @returns The element, or `null` when none has the ID, or `root` is another node.
 */
export function elementById(root: Node, id: string): Element | null {
  const holder = prototypeWith('getElementById', root) as Pick<Document, 'getElementById'> | null
  return holder === null
    ? null
    : (Reflect.apply(holder.getElementById, root, [id]) as Element | null)
}

/**
 * Whether `node` is an element.
 *
 * @param node - The node.
 * @returns Whether it is.
 */
export function isElement(node: Node): node is Element {
  return nodeType(node) === ELEMENT
}

/**
 * Whether `node` is a text.
 *
 * @param node - The node.
 * @returns Whether it is.
 */
export function isText(node: Node): node is Text {
  return nodeType(node) === TEXT
}

/**
 * Whether `node` is a shadow root.
 *
 * @param node - The node.
 * @returns Whether it is.
 */
export function isShadowRoot(node: Node): node is ShadowRoot {
  return nodeType(node) === FRAGMENT && 'host' in node
}

/**
 * What gives every node of a kind a property: the prototype of one of the
 * classes it is of.
 *
 * @param name - The property's name.
 * @param node - One of the nodes; an element that holds nothing without it.
 * @returns The prototype, or `null` when no class has the property.
 */
export function prototypeWith(
  name: string,
  node: Node = document.createElement('i')
): object | null {
  let at = Object.getPrototypeOf(node) as object | null
  while (at !== null && !Object.hasOwn(at, name)) {
    at = Object.getPrototypeOf(at) as object | null
  }
  return at
}

/**
 * What reads a property of a node, whatever the page names its own things.
 *
 * @param name - The property's name.
 * @returns A function that gives the property's value.
 */
function reader<Name extends keyof Properties>(name: Name): (node: Node) => Properties[Name] {
  const property = given(name)
  return node => property().get!.call(node) as Properties[Name]
}

/**
 * What the platform gives an element for a property.
 *
 * @param name - The property's name.
 * @returns A function that gives the property. It is found the first time, since a module may load where there is no page.
 */
function given(name: string): () => PropertyDescriptor {
  let property: PropertyDescriptor | undefined
  return () => (property ??= Object.getOwnPropertyDescriptor(prototypeWith(name), name)!)
}
